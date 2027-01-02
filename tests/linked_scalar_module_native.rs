#![cfg(unix)]
//! Actual Cranelift CLI + native JIT tests, not a Rust host evaluator.
//! This restricted trusted scalar profile emits independent native
//! Cranelift helper calls; it is not a sandbox, actor backend or AOT proof.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const HELPER: &str = "pub fnc increment(int value): int {\n  return value + 1;\n}\n\
    pub fnc twice(int value): int {\n  return value + value;\n}\n\
    fnc private_helper(int value): int {\n  return value + 1;\n}\n";
const ROOT_MAIN: &str = "import increment from \"+src/lib/helpers.atto\";\n\
    pub fnc main(): int { return increment(41); }\n";
const REL_MAIN: &str = "import increment from \"./lib/helpers.atto\";\n\
    pub fnc main(): int { return increment(41); }\n";

struct Project {
    base: PathBuf,
}
impl Project {
    fn new() -> Self {
        for _ in 0..64 {
            let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
            let base = std::env::temp_dir().join(format!(
                "atto-cranelift-link-{}-{ticket}",
                std::process::id()
            ));
            match fs::create_dir(&base) {
                Ok(()) => {
                    let project = Self { base };
                    project.write(
                        ".ores.pkg.toml",
                        "schema_version = \"1\"\n[package]\nname = \"link-native-test\"\n",
                    );
                    project.write("src/lib/helpers.atto", HELPER);
                    return project;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot create isolated test package: {e}"),
            }
        }
        panic!("test package path exhausted")
    }
    fn write(&self, path: &str, source: &str) -> PathBuf {
        let filename = self.base.join(path);
        fs::create_dir_all(filename.parent().expect("parent")).expect("create local dirs");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&filename)
            .expect("exclusive fixture create");
        file.write_all(source.as_bytes()).expect("write fixture");
        file.sync_all().expect("sync fixture");
        filename
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn invoke(mode: &str, entry: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(entry)
        .output()
        .expect("execute real Cranelift native compiler")
}
fn reject_all(entry: &Path, expected: &str) {
    for mode in ["check", "ir", "run"] {
        let output = invoke(mode, entry);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{mode} accepted invalid source; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stdout.is_empty(),
            "{mode} emitted CLIF or guest stdout on rejection"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.starts_with("orescranelift: ") && stderr.contains(expected),
            "{mode} wrong diagnostic for {expected}: {stderr}"
        );
        assert!(
            !stderr.contains("panicked at"),
            "{mode} host panic: {stderr}"
        );
    }
}

#[test]
fn two_modern_import_spelling_guests_compile_to_real_native_clif_and_run() {
    let project = Project::new();
    for (entry, source) in [
        ("src/main-root.atto", ROOT_MAIN),
        ("src/main-relative.atto", REL_MAIN),
        (
            "src/main-aliased.atto",
            "import increment as add_one from \"+src/lib/helpers.atto\";\n\
             fnc main(): int { return add_one(41); }\n",
        ),
    ] {
        let path = project.write(entry, source);
        let admitted = invoke("check", &path);
        assert_eq!(
            admitted.status.code(),
            Some(0),
            "check {}: {}",
            entry,
            String::from_utf8_lossy(&admitted.stderr)
        );
        assert!(admitted.stdout.is_empty());
        let clif = invoke("ir", &path);
        assert_eq!(
            clif.status.code(),
            Some(0),
            "ir {}: {}",
            entry,
            String::from_utf8_lossy(&clif.stderr)
        );
        assert!(String::from_utf8_lossy(&clif.stdout).contains("function"));
        let native = invoke("run", &path);
        assert_eq!(
            native.status.code(),
            Some(0),
            "run {}: {}",
            entry,
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(native.stdout, b"42\n", "native {entry} result");
        assert!(native.stderr.is_empty());
    }
}

#[test]
fn explicit_relative_core_folder_is_a_project_module() {
    let project = Project::new();
    project.write(
        "src/core/utf8_width_v1.atto",
        "define pub module utf8_width_v1 as pub fnc answer(): int { return 42; } end",
    );
    let source = project.write("src/core-local.atto", "import module utf8_width_v1 as local from \"./core/utf8_width_v1.atto\";\nfnc main(): int { return local.answer(); }");
    let output = invoke("run", &source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"42\n");
}

#[test]
fn qualified_module_calls_use_the_selected_modules_own_native_helpers() {
    let project = Project::new();
    project.write(
        "src/lib/math.atto",
        "define pub module math as\n\
           pub fnc step(int n): int { return increment(n); }\n\
           fnc increment(int n): int { return Integer.rem(n, 100) + 1; }\n\
         end\n",
    );
    project.write(
        "src/lib/other.atto",
        "define pub module math as\n\
           pub fnc step(int n): int { return increment(n); }\n\
           fnc increment(int n): int { return n + 2; }\n\
         end\n",
    );
    let entry = project.write(
        "src/qualified.atto",
        "import module math as one from \"./lib/math.atto\";\n\
         import module math as two from \"+src/lib/other.atto\";\n\
         fnc increment(int n): int { return n + 100; }\n\
         pub fnc main(): int { return two.step(one.step(n: 139)); }\n",
    );
    for mode in ["check", "ir", "run"] {
        let output = invoke(mode, &entry);
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        match mode {
            "check" => assert!(output.stdout.is_empty()),
            "ir" => assert_eq!(
                String::from_utf8_lossy(&output.stdout)
                    .matches("call ")
                    .count(),
                4
            ),
            "run" => assert_eq!(output.stdout, b"42\n"),
            _ => unreachable!(),
        }
    }
}

#[test]
fn canonical_package_resolves_local_modules_within_declared_source_roots() {
    let project = Project::new();
    project.write(
        ".atto.pkg.toml",
        r#"
            schema_version = "1"
            [project]
            name = "package-test"
            root = "."
            [source]
            roots = ["src", "verification"]
            import_paths = []
        "#,
    );
    project.write(
        "src/value.atto",
        "define pub module value as pub fnc answer(): int { return 42; } end",
    );
    project.write(
        "src/value.ores",
        "define pub module value as pub fnc answer(): int { return 0; } end",
    );
    project.write(
        "elsewhere/value.atto",
        "define pub module value as pub fnc answer(): int { return 0; } end",
    );
    for (file, literal) in [
        ("relative", "\"../src/value\""),
        ("root", "\"+/src/value.atto\""),
        ("relative_single", "'../src/value'"),
        ("root_single", "'+/src/value.atto'"),
    ] {
        let entry = project.write(
            &format!("verification/{file}.atto"),
            &format!("import module value from {literal};\npub fnc main(): int {{ return value.answer(); }}\n"),
        );
        let result = invoke("run", &entry);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"42\n");
    }
    for (file, spec, diagnostic) in [
        ("escape", "../../src/value", "E_LINK_OUTSIDE_PACKAGE"),
        (
            "outside",
            "../elsewhere/value",
            "E_LINK_OUTSIDE_SOURCE_ROOTS",
        ),
        ("legacy", "../src/value.ores", "E_LINK_PATH_SYNTAX"),
    ] {
        let entry = project.write(
            &format!("verification/{file}.atto"),
            &format!("import module value from \"{spec}\";\npub fnc main(): int {{ return value.answer(); }}\n"),
        );
        reject_all(&entry, diagnostic);
    }
    let fallback = Project::new();
    fallback.write(".atto.pkg.toml", "schema_version = \"unexpected\"\n");
    let entry = fallback.write("src/main.atto", ROOT_MAIN);
    reject_all(&entry, "E_LINK_INVALID_MANIFEST");
}

#[test]
fn single_quoted_function_import_never_falls_back_to_a_legacy_sibling() {
    let project = Project::new();
    project.write(
        ".atto.pkg.toml",
        "schema_version = \"1\"\n[project]\nname = \"single-quote-test\"\nroot = \".\"\n[source]\nroots = [\"src\"]\nimport_paths = []\n",
    );
    let entry = project.write(
        "src/main.atto",
        "import fnc value from './dep';\npub fnc main(): int { return value(); }\n",
    );
    project.write("src/dep.ores", "pub fnc value(): int { return 7; }\n");
    reject_all(&entry, "E_LINK_SOURCE_OPEN");
    project.write("src/dep.atto", "pub fnc value(): int { return 42; }\n");
    let run = invoke("run", &entry);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
    assert!(run.stderr.is_empty());
}

#[test]
fn module_imports_preserve_visibility_and_lexical_authority() {
    let project = Project::new();
    project.write(
        "src/lib/math.atto",
        "define pub module math as\n\
           pub fnc run(int n): int { return private_step(n); }\n\
           fnc private_step(int n): int { return n + 1; }\n\
         end\n",
    );
    project.write(
        "src/lib/private.atto",
        "define module math as pub fnc run(int n): int { return n; } end\n",
    );
    project.write(
        "src/lib/open.atto",
        "define pub module math as pub fnc run(int n): int { return caller(n); } end\n",
    );
    for (name, body, diagnostic) in [
        (
            "private-member",
            "return selected.private_step(41);",
            "E_LINK_MODULE_MEMBER_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "missing-member",
            "return selected.missing(41);",
            "E_LINK_MODULE_MEMBER_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "local-shadow",
            "val selected = 0; return selected.run(41);",
            "E_LINK_MODULE_ALIAS_SHADOW",
        ),
        ("bare-member", "return run(41);", "E_LINK_UNBOUND_CALLEE"),
    ] {
        let entry = project.write(
            &format!("src/{name}.atto"),
            &format!("import module math as selected from \"./lib/math.atto\";\npub fnc main(): int {{ {body} }}\n"),
        );
        reject_all(&entry, diagnostic);
    }
    // A module without `pub` belongs to its package, so a path import may name it.
    let plain = project.write(
        "src/plain-module.atto",
        "import module math from \"./lib/private.atto\";\npub fnc main(): int { return math.run(42); }\n",
    );
    let native = invoke("run", &plain);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, b"42\n");
    for (name, selector, file, diagnostic) in [
        (
            "wrong-name",
            "other",
            "math",
            "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
        ),
        ("ambient-capture", "math", "open", "E_LINK_UNBOUND_CALLEE"),
    ] {
        let entry = project.write(
            &format!("src/{name}.atto"),
            &format!("import module {selector} as selected from \"./lib/{file}.atto\";\nfnc caller(int n): int {{ return n; }}\npub fnc main(): int {{ return selected.run(42); }}\n"),
        );
        reject_all(&entry, diagnostic);
    }
}

#[test]
fn native_text_checks_nominal_types_and_stops_on_empty_needle() {
    let project = Project::new();
    project.write(
        "src/text.atto",
        "define pub module text as pub fnc echo(String value): String { return value; } end",
    );
    for (file, expression, diagnostic) in [
        (
            "not-a-handle",
            "return text.echo(1) == \"x\" ? 42 : 0;",
            "E_LINK_ARGUMENT_TYPE",
        ),
        (
            "not-an-int",
            "return text.echo(\"42\");",
            "E_LINK_RETURN_TYPE",
        ),
        (
            "typed-binding",
            "val String value = 1; return 42;",
            "E_LINK_BINDING_TYPE",
        ),
        (
            "wrong-needle",
            "return text.echo(\"x\").replace_literal(false, \"y\") == \"y\" ? 42 : 0;",
            "E_LINK_TEXT_OPERANDS",
        ),
    ] {
        let entry = project.write(
            &format!("src/{file}.atto"),
            &format!(
                "import module text from \"./text.atto\";\npub fnc main(): int {{ {expression} }}\n"
            ),
        );
        reject_all(&entry, diagnostic);
    }
    let failing = project.write(
        "src/empty-needle.atto",
        "import module text from \"./text.atto\";\n\
         pub fnc main(): int { return text.echo(\"x\").replace_literal(\"\", \"y\") == \"x\" ? 42 : 0; }\n",
    );
    assert!(invoke("check", &failing).status.success());
    let output = invoke("run", &failing);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("E_LINK_TEXT_OPERATION"));
}

#[test]
fn native_text_objects_link_and_retire_invocation_regions() {
    let project = Project::new();
    project.write(
        "src/text.atto",
        "define pub module text as pub fnc escape(String value): String { return value.replace_literal(\"&\", \"&amp;\"); } end",
    );
    let library = project.base.join("libatto_link_text_v1.a");
    let runtime_source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("native/linked_text_v1_runtime.rs");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let runtime = Command::new(rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "staticlib",
            "--crate-name",
            "atto_link_text_v1",
            "-D",
            "warnings",
            "-C",
            "opt-level=2",
            "--print",
            "native-static-libs",
        ])
        .arg(runtime_source)
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    let runtime_log = String::from_utf8_lossy(&runtime.stderr);
    assert!(runtime.status.success(), "{runtime_log}");
    let native_libs = runtime_log
        .lines()
        .find_map(|line| line.strip_prefix("note: native-static-libs: "))
        .expect("native runtime link flags");
    let host = project.write(
        "host.c",
        r#"
#include <stdint.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
extern int32_t atto_link_text_begin_v1(void);
extern void atto_link_text_end_v1(void);
int main(void) {
  int64_t value = -1;
  if (atto_link_text_begin_v1() != 0) return 1;
  if (oreslang_scalar_entry(0,0,0,0,&value) != 10 || value != -1) return 2;
  if (atto_link_text_begin_v1() != 10) return 3;
  atto_link_text_end_v1();
  for (unsigned i = 0; i < 3; ++i) {
    value = -1;
    if (oreslang_scalar_entry(0,0,0,0,&value) != EXPECT_STATUS) return 4;
    if (value != EXPECT_VALUE) return 5;
    if (atto_link_text_begin_v1() != 0) return 6;
    atto_link_text_end_v1();
  }
  return 0;
}
"#,
    );
    for (name, expression, status, value) in [
        (
            "success",
            r#"return text.escape("é&😀" + "") == "é&amp;😀" ? 42 : 0;"#,
            0,
            42,
        ),
        (
            "failure",
            r#"return text.escape("x").replace_literal("", "y") == "x" ? 42 : 0;"#,
            10,
            -1,
        ),
    ] {
        let entry = project.write(
            &format!("src/{name}.atto"),
            &format!(
                "import module text from \"./text.atto\";\npub fnc main(): int {{ {expression} }}\n"
            ),
        );
        let closed_object = invoke("emit-object", &entry);
        assert!(!closed_object.status.success());
        assert!(closed_object.stdout.is_empty());
        let object = invoke("emit-hosted-text-object-v1", &entry);
        assert!(
            object.status.success(),
            "{}",
            String::from_utf8_lossy(&object.stderr)
        );
        let object_path = project.base.join(format!("{name}.o"));
        fs::write(&object_path, object.stdout).unwrap();
        for optimization in ["-O0", "-O2"] {
            let executable = project.base.join(format!("{name}-{optimization}"));
            let link = Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", optimization])
                .arg(format!("-DEXPECT_STATUS={status}"))
                .arg(format!("-DEXPECT_VALUE={value}"))
                .arg(&host)
                .arg(&object_path)
                .arg(&library)
                .args(native_libs.split_whitespace())
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{}",
                String::from_utf8_lossy(&link.stderr)
            );
            let outcome = Command::new(executable).output().unwrap();
            assert!(
                outcome.status.success(),
                "{name} {optimization}: {:?}",
                outcome.status.code()
            );
        }
    }
}

#[test]
fn import_visibility_and_package_authority_fail_before_native_ir() {
    let project = Project::new();
    let cases = [
        (
            "src/reject-private.atto",
            "import private_helper from \"+src/lib/helpers.atto\";\nfnc main(): int { return private_helper(41); }\n",
            "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "src/reject-missing.atto",
            "import missing from \"+src/lib/helpers.atto\";\nfnc main(): int { return missing(41); }\n",
            "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "src/reject-retired-root.atto",
            "import increment from \"+/src/lib/helpers.atto\";\nfnc main(): int { return increment(41); }\n",
            "E_LINK_RETIRED_ROOT_PREFIX",
        ),
        (
            "src/reject-root-traversal.atto",
            "import increment from \"+src/../src/lib/helpers.atto\";\nfnc main(): int { return increment(41); }\n",
            "E_LINK_PATH_TRAVERSAL",
        ),
        (
            "src/reject-duplicate.atto",
            "import increment from \"+src/lib/helpers.atto\";\nimport twice as increment from \"+src/lib/helpers.atto\";\nfnc main(): int { return increment(41); }\n",
            "E_LINK_DUP_BINDING",
        ),
        (
            "src/reject-late-import.atto",
            "fnc main(): int { return increment(41); }\nimport increment from \"+src/lib/helpers.atto\";\n",
            "E_LINK_IMPORT_ORDER",
        ),
        (
            "src/reject-ambient-import.atto",
            "import increment from \"lib/helpers.atto\";\nfnc main(): int { return increment(41); }\n",
            "E_LINK_UNSUPPORTED_IMPORT_KIND",
        ),
    ];
    for (name, source, expected) in cases {
        let entry = project.write(name, source);
        reject_all(&entry, expected);
    }
}

#[test]
fn imported_nonlinear_helper_uses_real_native_call_and_returns_42() {
    let project = Project::new();
    let path = project.write(
        "src/native-double.atto",
        "import twice from \"+src/lib/helpers.atto\";\n\
         pub fnc main(): int { return twice(21); }\n",
    );
    let check = invoke("check", &path);
    assert_eq!(
        check.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(check.stdout.is_empty());
    let ir = invoke("ir", &path);
    assert_eq!(
        ir.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    assert!(
        String::from_utf8_lossy(&ir.stdout).contains("call "),
        "no native CLIF call"
    );
    let run = invoke("run", &path);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
    assert!(run.stderr.is_empty());
}

#[test]
fn nested_public_calls_and_lexical_val_initializers_execute_as_native_functions() {
    let project = Project::new();
    let path = project.write(
        "src/nested-native.atto",
        "import increment from \"+src/lib/helpers.atto\";\n\
         import twice from \"+src/lib/helpers.atto\";\n\
         pub fnc main(): int {\n\
           val intermediate = increment(20);\n\
           return twice(intermediate);\n\
         }\n",
    );
    let check = invoke("check", &path);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let ir = invoke("ir", &path);
    assert!(
        ir.status.success(),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    let source = String::from_utf8_lossy(&ir.stdout);
    assert!(
        source.matches("call ").count() >= 2,
        "nested native calls missing"
    );
    let run = invoke("run", &path);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
}

#[test]
fn checked_overflow_in_a_callee_or_an_argument_propagates_before_entry_output() {
    let project = Project::new();
    for (name, source) in [
        (
            "src/callee-overflow.atto",
            "import twice from \"+src/lib/helpers.atto\";\n\
             pub fnc main(): int { return twice(9223372036854775807); }\n",
        ),
        (
            "src/argument-overflow.atto",
            "import twice from \"+src/lib/helpers.atto\";\n\
             pub fnc main(): int { return twice(9223372036854775807 + 1); }\n",
        ),
    ] {
        let path = project.write(name, source);
        assert!(
            invoke("check", &path).status.success(),
            "{name} source rejected"
        );
        assert!(invoke("ir", &path).status.success(), "{name} CLIF rejected");
        let observed = invoke("run", &path);
        assert_eq!(observed.status.code(), Some(1), "{name} overflow wrapped");
        assert!(
            observed.stdout.is_empty(),
            "{name} wrote an output despite failure"
        );
        assert!(
            String::from_utf8_lossy(&observed.stderr).contains("i64 arithmetic overflow"),
            "{name}: {}",
            String::from_utf8_lossy(&observed.stderr)
        );
    }
}

#[test]
fn guest_linked_calls_reject_bad_arity_missing_symbol_and_recursive_graph() {
    let project = Project::new();
    let wrong_arity = project.write(
        "src/invalid-arity.atto",
        "import twice from \"+src/lib/helpers.atto\";\n\
         pub fnc main(): int { return twice(10, 11); }\n",
    );
    reject_all(&wrong_arity, "E_LINK_CALL_ARITY_OR_ENTRY");
    let unbound = project.write(
        "src/lib/unbound.atto",
        "pub fnc wrong(int x): int { return unknown(x); }\n",
    );
    assert!(unbound.is_file());
    let unbound_entry = project.write(
        "src/invalid-unbound.atto",
        "import wrong from \"+src/lib/unbound.atto\";\n\
         pub fnc main(): int { return 42; }\n",
    );
    reject_all(&unbound_entry, "E_LINK_UNBOUND_CALLEE");
    let cyclic = project.write(
        "src/lib/cycle.atto",
        "pub fnc cycle(int x): int { return cycle(x); }\n",
    );
    assert!(cyclic.is_file());
    let cyclic_entry = project.write(
        "src/invalid-cycle.atto",
        "import cycle from \"+src/lib/cycle.atto\";\n\
         pub fnc main(): int { return 42; }\n",
    );
    reject_all(&cyclic_entry, "E_LINK_CALL_CYCLE");
}

#[test]
fn modern_linked_imports_do_not_reinterpret_legacy_ores_entries() {
    let project = Project::new();
    let path = project.write(
        "src/legacy-linked.ores",
        "import twice from \"+src/lib/helpers.atto\";\n\
         pub fnc main(): int { return twice(21); }\n",
    );
    reject_all(&path, "E_LINK_ENTRY_REQUIRES_ATTO");
}

#[test]
fn graph_imports_may_not_repurpose_isolate_tenant_entry() {
    let project = Project::new();
    let path = project.write("src/isolate-link.atto", ROOT_MAIN);
    let output = invoke("isolate", &path);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("E_LINK_ISOLATE_UNSUPPORTED"));
}

#[test]
fn a_nested_manifest_cannot_be_crossed_by_a_project_root_import() {
    let project = Project::new();
    project.write("src/lib/.ores.pkg.toml", "[package]\nname = \"nested\"\n");
    let path = project.write("src/nested.atto", ROOT_MAIN);
    reject_all(&path, "E_LINK_NESTED_PACKAGE");
}

#[cfg(unix)]
#[test]
fn imported_source_symlinks_are_denied_by_descriptor_relative_source_open() {
    use std::os::unix::fs::symlink;
    let project = Project::new();
    let entry = project.write(
        "src/symlink-entry.atto",
        "import escaped from \"./external.atto\";\nfnc main(): int { return escaped(41); }\n",
    );
    let target = project.write(
        "outside.atto",
        "pub fnc escaped(int x): int { return x + 1; }\n",
    );
    symlink(&target, project.base.join("src/external.atto")).expect("create local fixture symlink");
    reject_all(&entry, "E_LINK_SOURCE_OPEN");
}

#[test]
fn oversized_imported_modules_are_rejected_before_any_native_code() {
    let project = Project::new();
    let oversized = format!(
        "pub fnc increment(int x): int {{ return x + 1; }}\n{}",
        " ".repeat(16 * 1024)
    );
    project.write("src/lib/overlarge.atto", &oversized);
    let entry = project.write(
        "src/overlarge.atto",
        "import increment from \"+src/lib/overlarge.atto\";\n\
         fnc main(): int { return increment(41); }\n",
    );
    reject_all(&entry, "E_LINK_SOURCE_BUDGET");
}

#[test]
fn nearest_legacy_package_blocks_parent_modern_authority() {
    let project = Project::new();
    project.write("src/.oreslangc.cfg.toml", "[project]\nname = \"legacy\"\n");
    let entry = project.write("src/legacy-subpackage.atto", ROOT_MAIN);
    reject_all(&entry, "E_LINK_LEGACY_PACKAGE_BOUNDARY");
}

#[test]
fn malformed_modern_manifest_does_not_grant_import_authority() {
    let project = Project::new();
    fs::remove_file(project.base.join(".ores.pkg.toml")).expect("delete test marker");
    project.write(
        ".ores.pkg.toml",
        "schema_version = \"1\"\n[package]\nname = \"x\"\n[unauthorized]\nsecret = \"path\"\n",
    );
    let entry = project.write("src/malformed-marker.atto", ROOT_MAIN);
    reject_all(&entry, "E_LINK_INVALID_MANIFEST");
}

#[test]
fn discarded_parameter_still_eagerly_evaluates_and_traps() {
    let project = Project::new();
    project.write(
        "src/lib/select_first.atto",
        "pub fnc select_first(int a, int b): int { return a; }\n",
    );
    let source = project.write(
        "src/eager-discarded-argument.atto",
        "import select_first from \"+src/lib/select_first.atto\";\n\
         pub fnc main(): int {\n\
           return select_first(42, 9223372036854775807 + 1);\n\
         }\n",
    );
    assert!(invoke("check", &source).status.success());
    assert!(invoke("ir", &source).status.success());
    let run = invoke("run", &source);
    assert_eq!(run.status.code(), Some(1));
    assert!(
        run.stdout.is_empty(),
        "discarded eager argument must still trap"
    );
    assert!(String::from_utf8_lossy(&run.stderr).contains("i64 arithmetic overflow"));
}

#[test]
fn unused_val_initializer_still_executes_and_traps_before_return() {
    let project = Project::new();
    project.write(
        "src/lib/eager.atto",
        "pub fnc eager(int x): int {\n\
           val unused = x + 1;\n\
           return 42;\n\
         }\n",
    );
    let path = project.write(
        "src/unused-val-error.atto",
        "import eager from \"+src/lib/eager.atto\";\n\
         pub fnc main(): int { return eager(9223372036854775807); }\n",
    );
    assert!(invoke("check", &path).status.success());
    assert!(invoke("ir", &path).status.success());
    let run = invoke("run", &path);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    assert!(String::from_utf8_lossy(&run.stderr).contains("i64 arithmetic overflow"));
}

#[test]
fn standalone_multi_function_atto_uses_real_native_calls_without_a_manifest() {
    let project = Project::new();
    fs::remove_file(project.base.join(".ores.pkg.toml")).expect("remove unused marker");
    let entry = project.write(
        "src/standalone-native.atto",
        r#"pub fnc twice(int value): int {
  return value + value;
}
pub fnc main(): int {
  return twice(21);
}
"#,
    );
    let check = invoke("check", &entry);
    assert_eq!(
        check.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(check.stdout.is_empty());
    let ir = invoke("ir", &entry);
    assert_eq!(
        ir.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    let clif = String::from_utf8_lossy(&ir.stdout);
    assert!(
        clif.contains("call "),
        "standalone helper was not a native call"
    );
    assert!(
        clif.contains("linked function twice"),
        "missing helper CLIF"
    );
    assert!(clif.contains("linked function main"), "missing entry CLIF");
    let native = invoke("run", &entry);
    assert_eq!(
        native.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, b"42\n");
    assert!(native.stderr.is_empty());
}

#[test]
fn standalone_multi_function_dormant_errors_fail_before_clif_or_execution() {
    let project = Project::new();
    for (name, source, expected) in [
        (
            "src/standalone-unbound.atto",
            "fnc unused(int x): int { return missing(x); }\nfnc main(): int { return 42; }\n",
            "E_LINK_UNBOUND_CALLEE",
        ),
        (
            "src/standalone-cycle.atto",
            "fnc unused(int x): int { return unused(x); }\nfnc main(): int { return 42; }\n",
            "E_LINK_CALL_CYCLE",
        ),
        (
            "src/standalone-duplicate.atto",
            "fnc main(): int { return 0; }\nfnc main(): int { return 42; }\n",
            "E_LINK_DUP_FUNCTION",
        ),
    ] {
        reject_all(&project.write(name, source), expected);
    }
}

#[test]
fn standalone_checked_helper_overflow_never_writes_guest_output() {
    let project = Project::new();
    let entry = project.write(
        "src/standalone-checked.atto",
        r#"pub fnc twice(int x): int { return x + x; }
pub fnc main(): int { return twice(9223372036854775807); }
"#,
    );
    assert!(invoke("check", &entry).status.success());
    assert!(invoke("ir", &entry).status.success());
    let run = invoke("run", &entry);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    assert!(String::from_utf8_lossy(&run.stderr).contains("i64 arithmetic overflow"));
}

#[test]
fn standalone_name_first_formals_keep_real_native_calls_and_checked_status() {
    let project = Project::new();
    let entry = project.write(
        "src/name-first-double.atto",
        "pub fnc twice(value: int): int { return value + value; }\n         pub fnc main(): int { return twice(21); }\n",
    );
    assert!(invoke("check", &entry).status.success());
    let ir = invoke("ir", &entry);
    assert!(
        ir.status.success(),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    assert!(String::from_utf8_lossy(&ir.stdout).contains("call "));
    let run = invoke("run", &entry);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
}

#[test]
fn standalone_name_first_and_type_first_formals_are_equivalent_but_untyped_rejects() {
    let project = Project::new();
    for (name, callable) in [
        (
            "typed-first",
            "fnc twice(int value): int { return value + value; }",
        ),
        (
            "named-first",
            "fnc twice(value: int): int { return value + value; }",
        ),
    ] {
        let entry = project.write(
            &format!("src/{name}.atto"),
            &format!("{callable}\nfnc main(): int {{ return twice(21); }}\n"),
        );
        assert_eq!(invoke("run", &entry).stdout, b"42\n", "{name}");
    }
    for (name, bad_formal) in [
        ("untyped", "value"),
        ("wrong-type", "value: bool"),
        ("duplicate", "int value, value: int"),
    ] {
        let entry = project.write(
            &format!("src/deny-{name}.atto"),
            &format!("fnc twice({bad_formal}): int {{ return 42; }}\n                fnc main(): int {{ return twice(21); }}\n"),
        );
        for mode in ["check", "ir", "run"] {
            let result = invoke(mode, &entry);
            assert_eq!(result.status.code(), Some(1), "{name} {mode} admitted");
            assert!(result.stdout.is_empty(), "{name} {mode} emitted output");
        }
    }
}

#[test]
fn standalone_inlineable_calls_use_real_native_function_abi_not_expression_substitution() {
    let project = Project::new();
    fs::remove_file(project.base.join(".ores.pkg.toml"))
        .expect("standalone compilation must not need a package marker");
    let entry = project.write(
        "src/standalone-linear-calls.atto",
        "fnc double(int x): int { return x * 2; }\n\
         fnc add_two(int x): int { return x + 2; }\n\
         pub fnc main(): int { return add_two(double(20)); }\n",
    );
    let check = invoke("check", &entry);
    assert_eq!(
        check.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(check.stdout.is_empty(), "check must be non-executing");
    let ir = invoke("ir", &entry);
    assert_eq!(
        ir.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    let clif = String::from_utf8_lossy(&ir.stdout);
    assert!(
        clif.contains("; linked function double"),
        "standalone double has no CLIF"
    );
    assert!(
        clif.contains("; linked function add_two"),
        "standalone add_two has no CLIF"
    );
    assert!(
        clif.contains("; linked function main"),
        "standalone main has no CLIF"
    );
    assert!(
        clif.matches("call ").count() >= 2,
        "nested helpers were inlined: {clif}"
    );
    let run = invoke("run", &entry);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
    assert!(run.stderr.is_empty());
}

#[test]
fn standalone_native_calls_preserve_checked_eager_arguments_and_unused_val_initializers() {
    let project = Project::new();
    let cases = [
        (
            "src/standalone-discarded-argument.atto",
            "fnc first(int a, int b): int { return a; }\n\
             pub fnc main(): int { return first(42, 9223372036854775807 + 1); }\n",
        ),
        (
            "src/standalone-unused-val.atto",
            "fnc first(int x): int { val unused = x + 1; return 42; }\n\
             pub fnc main(): int { return first(9223372036854775807); }\n",
        ),
    ];
    for (name, source) in cases {
        let entry = project.write(name, source);
        let check = invoke("check", &entry);
        assert!(
            check.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
        let ir = invoke("ir", &entry);
        assert!(
            ir.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&ir.stderr)
        );
        assert!(
            String::from_utf8_lossy(&ir.stdout).contains("call "),
            "{name}: missing native helper call"
        );
        let run = invoke("run", &entry);
        assert_eq!(run.status.code(), Some(1), "{name} incorrectly succeeded");
        assert!(
            run.stdout.is_empty(),
            "{name} emitted a successful result on overflow"
        );
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("i64 arithmetic overflow"),
            "{name}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn multiline_block_comment_with_import_looking_text_is_not_a_module_import() {
    let project = Project::new();
    fs::remove_file(project.base.join(".ores.pkg.toml"))
        .expect("comment-only source needs no package marker");
    let entry = project.write(
        "src/multiline-comment.atto",
        "/* narrative only\n\
         import missing from \"+src/private/absent.atto\";\n\
         /* nested import ignored too */\n\
         */\n\
         pub fnc main(): int { return 42; }\n",
    );
    for mode in ["check", "ir", "run"] {
        let outcome = invoke(mode, &entry);
        assert_eq!(
            outcome.status.code(),
            Some(0),
            "{mode}: {}",
            String::from_utf8_lossy(&outcome.stderr)
        );
        if mode == "run" {
            assert_eq!(outcome.stdout, b"42\n");
        } else if mode == "check" {
            assert!(outcome.stdout.is_empty(), "check may not emit guest output");
        }
    }
}

#[test]
fn genuine_import_with_block_comment_trivia_compiles_and_runs() {
    let project = Project::new();
    let entry = project.write(
        "src/block-comment-plus-import.atto",
        "/* nested /* documentation */\n\
         import missing from \"+src/absent.atto\";\n\
         */ import twice from \"+src/lib/helpers.atto\"; /* header note */\n\
         pub fnc main(): int { return twice(/* input */ 21); }\n",
    );
    for mode in ["check", "ir", "run"] {
        let outcome = invoke(mode, &entry);
        assert_eq!(
            outcome.status.code(),
            Some(0),
            "{mode}: {}",
            String::from_utf8_lossy(&outcome.stderr)
        );
        if mode == "run" {
            assert_eq!(outcome.stdout, b"42\n");
        }
    }
}

#[test]
fn unterminated_comment_after_import_is_rejected_before_native_ir() {
    let project = Project::new();
    let entry = project.write(
        "src/unterminated-comment.atto",
        &format!("{ROOT_MAIN}/* unclosed\n"),
    );
    reject_all(&entry, "unterminated block comment");
}

#[test]
fn shared_atto_xo_debit_corpus_executes_unchanged_linked_native_guests() {
    const CORPUS: &str = include_str!("../contracts/atto-xo-checked-debit-v1/cases.tsv");
    let corpus_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("contracts/atto-xo-checked-debit-v1/cases.tsv");
    let digest = Command::new("git")
        .arg("hash-object")
        .arg(&corpus_path)
        .output()
        .expect("hash exact shared source corpus");
    assert!(digest.status.success());
    assert_eq!(
        String::from_utf8(digest.stdout).unwrap().trim(),
        "6831dbd0c18eeaa2078fa5f3e324d0f88b40771e"
    );
    let project = Project::new();
    fs::remove_file(project.base.join(".ores.pkg.toml")).expect("remove unused marker");
    let mut seen = std::collections::HashSet::new();
    let mut values = 0;
    let mut overflows = 0;
    for line in CORPUS.lines() {
        let fields: Vec<_> = line.split('|').collect();
        let [id, expected, _, _, _, _, _, source]: [&str; 8] =
            fields.try_into().expect("eight reviewed corpus columns");
        assert!(seen.insert(id), "duplicate case {id}");
        let entry = project.write(&format!("src/debit-{id}.atto"), &format!("{source}\n"));
        let check = invoke("check", &entry);
        assert_eq!(
            (check.status.code(), check.stdout.as_slice()),
            (Some(0), b"".as_slice()),
            "{id} admission: {}",
            String::from_utf8_lossy(&check.stderr)
        );
        assert!(check.stderr.is_empty());
        let ir = invoke("ir", &entry);
        assert_eq!(ir.status.code(), Some(0), "{id} IR");
        assert!(ir.stderr.is_empty());
        let clif = String::from_utf8(ir.stdout).expect("CLIF UTF-8");
        assert!(
            clif.contains("linked function debit"),
            "{id} missing helper"
        );
        assert!(clif.contains("linked function main"), "{id} missing entry");
        assert!(clif.contains("call "), "{id} missing native call");

        let run = invoke("run", &entry);
        if expected == "overflow" {
            assert_eq!(run.status.code(), Some(1), "{id} overflow wrapped");
            assert!(run.stdout.is_empty(), "{id} emitted a partial value");
            let diagnostic = String::from_utf8_lossy(&run.stderr);
            assert!(
                diagnostic.starts_with("orescranelift: ")
                    && diagnostic.contains("i64 arithmetic overflow")
                    && !diagnostic.contains("panicked at"),
                "{id} unexpected failure: {diagnostic}"
            );
            overflows += 1;
        } else {
            assert!(
                matches!(expected, "42" | "43"),
                "{id} invalid expected value"
            );
            assert_eq!(
                run.status.code(),
                Some(0),
                "{id}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(run.stdout, format!("{expected}\n").as_bytes(), "{id}");
            assert!(run.stderr.is_empty());
            values += 1;
        }
    }
    assert_eq!((seen.len(), values, overflows), (7, 3, 4));
}

#[test]
fn file_local_module_native_visibility_and_namespace() {
    let project = Project::new();
    let valid = project.write("src/file-local.atto",
        "define module Billing as fnc hidden(int x): int { return x+1; } pub fnc identity(int x): int { return hidden(x); } end define module Other as pub fnc identity(int x): int { return x+2; } end pub fnc main(): int { return Billing.identity(19)+Other.identity(20); }");
    let result = invoke("run", &valid);
    assert!(result.status.success(), "{:?}", result);
    assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), "42");
    for (i, source) in [
        "define module Billing as fnc hidden(int x): int { return x; } end pub fnc main(): int { return Billing.hidden(42); }",
        "define module Billing as pub fnc identity(int x): int { return x; } end pub fnc main(): int { return identity(42); }",
        "define module Billing as pub fnc identity(int x): int { return x; } end define module Billing as pub fnc other(): int { return 1; } end pub fnc main(): int { return 42; }",
        "define module Billing as pub fnc identity(int x): int { return x; } pub fnc main(): int { return 42; }",
    ].iter().enumerate() {
        let path = project.write(&format!("src/file-local-deny-{i}.atto"), source);
        for mode in ["check", "ir", "run"] {
            let result = invoke(mode, &path);
            assert!(!result.status.success(), "{mode}: {source}");
            assert!(result.stdout.is_empty(), "{mode}: {source}");
        }
    }
}

#[test]
fn declared_path_dependency_export_executes_the_real_module() {
    let project = Project::new();
    project.write(
        "app/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.app"
version = "1.0.0"
[dependencies]
"@acme.demo.provider" = { path = "../provider" }
"#,
    );
    project.write(
        "provider/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.provider"
version = "1.0.0"
[namespaces]
"routing.api" = "src/router.atto"
"routing.internal" = "src/internal.atto"
default = "src/lib.atto"
[exports]
"public/router" = "routing.api"
"public/internal" = "routing.internal"
"#,
    );
    project.write(
        "provider/src/lib.atto",
        "define pub module router as pub fnc twice(int n): int { return n * 3; } end\n",
    );
    project.write(
        "provider/src/internal.atto",
        "namespace routing.internal;\ndefine module internal as pub fnc one(): int { return 1; } end\n",
    );
    project.write(
        "provider/src/router.atto",
        "namespace routing.api;\ndefine pub module router as\n\
           pub fnc twice(int n): int { return n * 2; }\n\
           fnc private_helper(int n): int { return n + 1; }\n\
         end\n",
    );
    let entry = project.write(
        "app/main.atto",
        "import module router as route from pkg '@acme.demo.provider/public/router';\n\
         pub fnc main(): int { return route.twice(21); }\n",
    );
    let native = invoke("run", &entry);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, b"42\n");
    // The package root offers the default namespace and every named one.
    let from_root = project.write(
        "app/from-root.atto",
        "import module router from pkg '@acme.demo.provider';\n\
         import module routing.api.router as api from pkg '@acme.demo.provider';\n\
         pub fnc main(): int { return router.twice(10) + api.twice(6); }\n",
    );
    let native = invoke("run", &from_root);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, b"42\n");
    let object = invoke("emit-object", &entry);
    assert!(
        object.status.success(),
        "{}",
        String::from_utf8_lossy(&object.stderr)
    );
    let object_path = project.base.join("linked-package.o");
    fs::write(&object_path, object.stdout).unwrap();
    let host = project.write("host.c", "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) { int64_t value = -1; return oreslang_scalar_entry(0,0,0,0,&value) != 0 || value != 42; }\n");
    for optimization in ["-O0", "-O2"] {
        let executable = project.base.join(format!("package-{optimization}"));
        let link = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", optimization])
            .arg(&host)
            .arg(&object_path)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            link.status.success(),
            "{}",
            String::from_utf8_lossy(&link.stderr)
        );
        assert!(Command::new(executable).status().unwrap().success());
    }
    for (name, source, diagnostic) in [
        (
            "undeclared",
            "import module router from pkg \"@acme.demo.other/public/router\";",
            "E_PACKAGE_UNDECLARED",
        ),
        (
            "private-path",
            "import module router from pkg \"@acme.demo.provider/src/router.atto\";",
            "E_PACKAGE_NAMESPACE",
        ),
        (
            "wrong-module",
            "import module other from pkg \"@acme.demo.provider/public/router\";",
            "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "plain-module",
            "import module internal from pkg \"@acme.demo.provider/public/internal\";",
            "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
        ),
        (
            "relative-escape",
            "import module router from \"../provider/src/router.atto\";",
            "E_LINK_OUTSIDE_PACKAGE",
        ),
    ] {
        let path = project.write(
            &format!("app/{name}.atto"),
            &format!("{source}\npub fnc main(): int {{ return 42; }}\n"),
        );
        reject_all(&path, diagnostic);
    }
    let private = project.write("app/private.atto", "import module router from pkg \"@acme.demo.provider/public/router\";\npub fnc main(): int { return router.private_helper(41); }\n");
    reject_all(&private, "E_LINK_");
}

#[test]
fn a_library_may_import_a_namespace_that_the_program_shares() {
    let project = Project::new();
    let manifest = |name: &str, needs: &str, file: &str| {
        format!(
            "[package]\nname = \"@acme.demo.{name}\"\nversion = \"1.0.0\"\n[dependencies]\n\
            \"@acme.demo.{needs}\" = {{ path = \"../{needs}\" }}\n[namespaces]\ndefault = \"{file}\"\n"
        )
    };
    project.write("app/.atto.pkg.toml", &manifest("app", "lib", "api.atto"));
    project.write("lib/.atto.pkg.toml", &manifest("lib", "app", "lib.atto"));
    project.write(
        "app/api.atto",
        "pub fnc inc(int n): int { return n + 1; }\n",
    );
    let program = "import fnc twice from pkg \"@acme.demo.lib\";\n\
        pub fnc main(): int { return twice(20); }\n\
        pub fnc extra(int n): int { return n; }\n";
    let path = project.write("app/main.atto", program);
    // Another program and another user of the library, in the same namespace.
    project.write("app/tool.atto", program);
    project.write(
        "app/report.atto",
        "import fnc twice from pkg \"@acme.demo.lib\";\n\
        pub fnc report(): int { return twice(1); }\n",
    );
    project.write("app/more.atto", "pub fnc more(int n): int { return n; }\n");
    let library = project.write("lib/lib.atto", "");
    let check = |parameter: &str, comment: &str, call: &str| {
        fs::write(
            &library,
            format!(
                "import default as app from pkg \"@acme.demo.app\";\n// {comment}\n\
                pub fnc twice(int {parameter}): int {{ return {call}({parameter}) * 2; }}\n"
            ),
        )
        .unwrap();
        let outcome = invoke("check-nominal-source-v1", &path);
        let stderr = String::from_utf8_lossy(&outcome.stderr).into_owned();
        (outcome.status.success(), stderr)
    };
    // Only `app.name` uses a name of the namespace.
    for (parameter, comment, call) in [
        ("n", "used by the main program", "app.inc"),
        ("n", "see app.report", "app.inc"),
        ("report", "", "app.inc"),
        ("main", "", "app /* main */ . inc"),
        ("n", "", "app.more"),
        ("n", "", "(app).more"),
    ] {
        let (accepted, stderr) = check(parameter, comment, call);
        assert!(accepted, "{parameter} {comment} {call}: {stderr}");
        assert_eq!(stderr.matches("W_PACKAGE_CYCLE").count(), 1, "{stderr}");
    }
    // Here the files really need each other.
    for call in ["app.extra", "app.report"] {
        let (accepted, stderr) = check("n", "", call);
        assert!(!accepted, "{call}");
        assert!(
            stderr.contains("E_LINK_CYCLIC_IMPORT_UNSUPPORTED"),
            "{call}: {stderr}"
        );
    }
    // The program's own syntax error is not hidden by a cycle.
    fs::write(&path, program.replace("return n;", "return ;;n")).unwrap();
    let (accepted, stderr) = check("n", "", "app.inc");
    assert!(!accepted && !stderr.contains("E_LINK"), "{stderr}");
}

#[test]
fn a_namespace_keeps_its_dotted_name_and_all_its_files() {
    let project = Project::new();
    project.write(
        "app/.atto.pkg.toml",
        "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n[dependencies]\n\
        \"@acme.demo.lib\" = { path = \"../lib\" }\n",
    );
    project.write(
        "lib/.atto.pkg.toml",
        "[package]\nname = \"@acme.demo.lib\"\nversion = \"1.0.0\"\n[namespaces]\n\
        \"net.http\" = \"one.atto\"\n",
    );
    for name in ["one", "two"] {
        let source = format!("namespace net.http;\npub fnc {name}(): int {{ return 1; }}\n");
        project.write(&format!("lib/{name}.atto"), &source);
    }
    for (at, import, call) in [
        (0, "import net.http", "net.http.two()"),
        (1, "import namespace net.http", "net.http.two()"),
        (2, "import net.http as h", "h.two() + h.one()"),
    ] {
        let path = project.write(
            &format!("app/main{at}.atto"),
            &format!(
                "{import} from pkg \"@acme.demo.lib\";\n\
                pub fnc main(): int {{ return {call}; }}\n"
            ),
        );
        let outcome = invoke("check-nominal-source-v1", &path);
        let stderr = String::from_utf8_lossy(&outcome.stderr);
        assert!(outcome.status.success(), "{import}: {stderr}");
    }
}

#[test]
fn a_ring_of_many_packages_links() {
    // The language asks for 64 packages; 128 is the limit here.
    for (count, accepted) in [(64, true), (128, true), (129, false)] {
        let project = Project::new();
        for at in 0..count {
            let next = (at + 1) % count;
            project.write(
                &format!("p{at}/.atto.pkg.toml"),
                &format!(
                    "[package]\nname = \"@acme.demo.p{at}\"\nversion = \"1.0.0\"\n[dependencies]\n\
                    \"@acme.demo.p{next}\" = {{ path = \"../p{next}\" }}\n\
                    [namespaces]\nm = \"m.atto\"\n[exports]\nm = \"m\"\n"
                ),
            );
        }
        project.write(
            "p1/m.atto",
            "namespace m;\ndefine pub module m as\n  pub fnc n(): int { return 42; }\nend\n",
        );
        let path = project.write(
            "p0/main.atto",
            "import module m from pkg \"@acme.demo.p1/m\";\n\
            pub fnc main(): int { return m.n(); }\n",
        );
        let outcome = invoke("run", &path);
        let stderr = String::from_utf8_lossy(&outcome.stderr);
        assert_eq!(outcome.status.success(), accepted, "{count}: {stderr}");
        let code = if accepted {
            "W_PACKAGE_CYCLE"
        } else {
            "E_PACKAGE_LIMIT"
        };
        assert_eq!(stderr.matches(code).count(), 1, "{count}: {stderr}");
    }
}

#[test]
fn packages_that_depend_on_each_other_run_with_one_warning() {
    let project = Project::new();
    project.write(
        "app/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.app"
version = "1.0.0"
[dependencies]
"@acme.demo.provider" = { path = "../provider" }
[namespaces]
base = "src/base.atto"
[exports]
base = "base"
"#,
    );
    project.write(
        "app/src/base.atto",
        "namespace base;\n\
        define pub module base as\n\
          pub fnc one(int n): int { return n + 1; }\n\
        end\n",
    );
    let provider = |path: &str| {
        format!(
            r#"[package]
name = "@acme.demo.provider"
version = "1.0.0"
[dependencies]
"@acme.demo.app" = {{ path = "../app" }}
"@acme.demo.provider" = {{ path = "{path}" }}
[namespaces]
router = "src/router.atto"
[exports]
router = "router"
"#
        )
    };
    let itself = "\"@acme.demo.provider\" = { path = \"../provider\" }\n";
    project.write(
        "provider/.atto.pkg.toml",
        &provider("../provider").replace(itself, ""),
    );
    // The library imports a file of the app, and that file imports nothing. The
    // library has a file with the same path, which must not take its place.
    project.write(
        "provider/src/base.atto",
        "namespace base;\n\
        define pub module base as\n\
          pub fnc one(int n): int { return n + 900; }\n\
        end\n",
    );
    project.write(
        "provider/src/router.atto",
        "namespace router;\n\
        import module base as app from pkg \"@acme.demo.app/base\";\n\
        define pub module router as\n\
          pub fnc answer(int n): int { return app.one(n) * 2; }\n\
        end\n",
    );
    let path = project.write(
        "app/main.atto",
        "import module router from pkg \"@acme.demo.provider/router\";\n\
        pub fnc main(): int { return router.answer(20); }\n",
    );
    let outcome = invoke("run", &path);
    let stderr = String::from_utf8_lossy(&outcome.stderr);
    assert!(outcome.status.success(), "{stderr}");
    assert_eq!(outcome.stdout, b"42\n");
    assert_eq!(
        stderr.matches("W_PACKAGE_CYCLE").count(),
        1,
        "one line for one cycle: {stderr}"
    );
    assert!(
        stderr.contains("@acme.demo.app -> @acme.demo.provider -> @acme.demo.app;"),
        "{stderr}"
    );
    // The same name in two folders stays an error inside a cycle, and a package
    // that depends on itself is one too.
    let manifest = project.base.join("provider/.atto.pkg.toml");
    fs::write(
        &manifest,
        provider("../provider").replace("\"../app\"", "\"../other\""),
    )
    .expect("replace the manifest");
    reject_all(&path, "E_PACKAGE_DUPLICATE");
    fs::write(
        &manifest,
        provider("../provider").replace("\"@acme.demo.app\" = { path = \"../app\" }\n", ""),
    )
    .expect("replace the manifest");
    reject_all(
        &path,
        "E_PACKAGE_CYCLE: '@acme.demo.provider' depends on itself",
    );
}

#[test]
fn transitive_modules_resolve_in_the_importing_package_and_emit_native_calls() {
    let project = Project::new();
    project.write(
        "app/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.app"
version = "1.0.0"
[dependencies]
"@acme.demo.spin" = { path = "../spin" }
"#,
    );
    project.write(
        "spin/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.spin"
version = "1.0.0"
[dependencies]
"@acme.demo.router" = { path = "../router" }
[namespaces]
spin = "src/spin.atto"
[exports]
spin = "spin"
"#,
    );
    project.write(
        "router/.atto.pkg.toml",
        r#"[package]
name = "@acme.demo.router"
version = "1.0.0"
[namespaces]
routing = "src/routing.atto"
[exports]
routing = "routing"
"#,
    );
    project.write(
        "router/src/routing.atto",
        "namespace routing;\n\
        define pub module routing as\n\
          pub fnc double(int n): int { return n * 2; }\n\
        end\n",
    );
    project.write(
        "spin/src/step.atto",
        "pub fnc increase(int n): int { return n + 1; }\n",
    );
    project.write(
        "spin/src/spin.atto",
        "namespace spin;\n\
        import module routing as route from pkg \"@acme.demo.router/routing\";\n\
        import increase as inc from \"./step.atto\";\n\
        define pub module spin as\n\
          pub fnc compute(int n): int { return route.double(inc(n)); }\n\
        end\n",
    );
    let entry = project.write(
        "app/main.atto",
        "namespace demo;\n\
        import module spin as web from pkg \"@acme.demo.spin/spin\";\n\
        pub fnc main(): int { return web.compute(20); }\n",
    );
    let outcome = invoke("run", &entry);
    assert!(
        outcome.status.success(),
        "{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    assert_eq!(outcome.stdout, b"42\n");
    let object = invoke("emit-object", &entry);
    assert!(
        object.status.success(),
        "{}",
        String::from_utf8_lossy(&object.stderr)
    );
    let object_path = project.base.join("transitive.o");
    fs::write(&object_path, object.stdout).unwrap();
    let host = project.write("host-transitive.c", "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) { int64_t value = -1; return oreslang_scalar_entry(0,0,0,0,&value) != 0 || value != 42; }\n");
    let executable = project.base.join("transitive");
    let link = Command::new("cc")
        .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror"])
        .arg(host)
        .arg(object_path)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    assert!(Command::new(executable).status().unwrap().success());

    let undeclared = project.write(
        "app/undeclared.atto",
        "import module routing from pkg \"@acme.demo.router/routing\";\n\
        pub fnc main(): int { return routing.double(21); }\n",
    );
    reject_all(&undeclared, "E_PACKAGE_UNDECLARED");
    let private = project.write(
        "app/private.atto",
        "import module spin from pkg \"@acme.demo.spin/spin\";\n\
        pub fnc main(): int { return route.double(21); }\n",
    );
    reject_all(&private, "E_PIPE_PARSE");
    fs::write(
        project.base.join("spin/src/step.atto"),
        "import module spin from \"./spin.atto\";\n\
        pub fnc increase(int n): int { return n + 1; }\n",
    )
    .unwrap();
    reject_all(&entry, "E_LINK_CYCLIC_IMPORT_UNSUPPORTED");
}
