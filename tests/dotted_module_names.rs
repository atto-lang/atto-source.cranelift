#![cfg(unix)]
//! Dotted module names through the real CLI and native JIT
//! (atto-spec import-selectors-v1, sections 2 and 4).
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const BAZ: &str = "define pub module foo.bar.baz as\n\
    pub fnc twice(int n): int { return scale(n, 2); }\n\
    fnc scale(int n, int by): int { return n * by; }\nend\n";
const BAR: &str = "import module foo.bar.baz as inner from \"./baz.atto\";\n\
    define pub module foo.bar {\n\
    pub fnc four(int n): int { return inner.twice(inner.twice(n)); }\n}\n";
const FOO: &str = "define pub module foo { pub fnc one(): int { return 1; } }\n";

struct Package(PathBuf);
impl Package {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!(
            "atto-cranelift-dotted-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&base).expect("package directory");
        let package = Self(base);
        package.write(
            ".ores.pkg.toml",
            "schema_version = \"1\"\n[package]\nname = \"dotted\"\n",
        );
        for (name, source) in [("baz", BAZ), ("bar", BAR), ("foo", FOO)] {
            package.write(&format!("src/{name}.atto"), source);
        }
        package
    }
    fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).expect("package directory");
        fs::write(&path, source).expect("package file");
        path
    }
    fn invoke(&self, mode: &str, source: &str) -> Output {
        let entry = self.write("src/main.atto", source);
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(mode)
            .arg(entry)
            .output()
            .expect("run the compiler")
    }
    fn prints(&self, source: &str, expected: &str) {
        let output = self.invoke("run", source);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{source}\n{stderr}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{source}"
        );
    }
    fn rejects(&self, source: &str, reason: &str) {
        for mode in ["check", "run"] {
            let output = self.invoke(mode, source);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{mode} {source}\n{stderr}");
            assert!(output.stdout.is_empty(), "{mode} {source}");
            assert!(stderr.contains(reason), "{mode} {source}\n{stderr}");
        }
    }
}
impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const IMPORTS: &str = "import module foo.bar.baz from \"./baz.atto\";\n\
    import module foo.bar from \"./bar.atto\";\n\
    import module foo from \"./foo.atto\";\n";

#[test]
fn imported_dotted_modules_run_natively() {
    let package = Package::new();
    package.prints(
        &format!(
            "{IMPORTS}fnc shadow(int bar): int {{ return bar + foo.one(); }}\n\
             pub fnc main(): int {{ return foo.bar.baz.twice(10) + foo.bar.four(5) + shadow(1); }}\n"
        ),
        "42\n",
    );
    package.prints(
        "import module foo.bar.baz as math from \"./baz.atto\";\n\
         pub fnc main(): int { return math.twice(21); }\n",
        "42\n",
    );
}

#[test]
fn file_local_modules_accept_both_body_forms() {
    let package = Package::new();
    for body in ["{ BODY }", "as BODY end"] {
        let module = body.replace("BODY", "pub fnc twice(int n): int { return n * 2; }");
        package.prints(
            &format!(
                "define module foo.bar.baz {module}\ndefine module foo {module}\n\
                 pub fnc main(): int {{ return foo.bar.baz.twice(20) + foo.twice(1); }}\n"
            ),
            "42\n",
        );
    }
}

#[test]
fn unknown_private_and_ambiguous_paths_are_rejected() {
    let package = Package::new();
    let import = "import module foo.bar.baz from \"./baz.atto\";\n";
    for call in [
        "foo.bar.twice(1)",
        "bar.baz.twice(1)",
        "foo.bar.baz.scale(1, 2)",
    ] {
        package.rejects(
            &format!("{import}pub fnc main(): int {{ return {call}; }}\n"),
            "E_",
        );
    }
    package.rejects(
        &format!("{import}pub fnc main(): int {{ val foo = 1; return foo.bar.baz.twice(foo); }}\n"),
        "E_MODULE_PATH_AMBIGUOUS",
    );
    package.rejects(
        "import module foo.bar.baz as math from \"./baz.atto\";\n\
         pub fnc main(): int { return foo.bar.baz.twice(1); }\n",
        "E_",
    );
    package.rejects(
        "import module foo.bar from \"./baz.atto\";\npub fnc main(): int { return foo.bar.twice(1); }\n",
        "E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING",
    );
    package.rejects(
        "import module foo.bar.baz as a.b from \"./baz.atto\";\npub fnc main(): int { return a.b.twice(1); }\n",
        "E_LINK_IMPORT_NAME",
    );
}

#[test]
fn malformed_module_headers_are_rejected() {
    let package = Package::new();
    for header in [
        "foo. as BODY end",
        ".foo as BODY end",
        "foo..bar as BODY end",
        "foo.bar { BODY end",
        "foo.bar as BODY }",
        "a.b.c.d.e.f.g.h.i as BODY end",
    ] {
        let module = header.replace("BODY", "pub fnc one(): int { return 1; }");
        package.rejects(
            &format!("define module {module}\npub fnc main(): int {{ return 1; }}\n"),
            "E_",
        );
    }
    for name in ["class", "foo.class"] {
        for body in ["as BODY end", "{ BODY }"] {
            let module = body.replace("BODY", "pub fnc one(): int { return 1; }");
            package.rejects(
                &format!("define module {name} {module}\npub fnc main(): int {{ return 1; }}\n"),
                "E_RESERVED",
            );
        }
    }
}

#[test]
fn nominal_sources_resolve_types_and_calls_through_dotted_modules() {
    let package = Package::new();
    package.write(
        "src/shapes.atto",
        "define pub module geo.shapes {\n\
         define pub class Box as\n pub val int size;\n\
         pub constructor(int size) { self.size = size; }\n\
         pub fnc doubled(self): int { return self.size * 2; }\n end\n\
         pub fnc make(int n): Box { return new Box(n); }\n}\n",
    );
    let output = package.invoke(
        "check-nominal-source-v1",
        "import module geo.shapes from \"./shapes.atto\";\n\
         pub fnc main(): int { val geo.shapes.Box box = geo.shapes.make(21); return box.size; }\n",
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
}
