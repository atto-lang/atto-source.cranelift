//! Programs can import every file of the shared library (atto-common-source) as
//! `"atto.<layer>/<name>"`. The library's guest programs check what the files do.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// Files that this compiler cannot compile yet.
const UNSUPPORTED: [&str; 2] = [
    // Units of measure exist only in the scalar compiler.
    "core/measure",
    // Reads the environment through a runtime function that is missing here.
    "std/env",
];

fn check(source: &str) -> Output {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("atto-shared-import-{}-{id}.atto", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, source).expect("write program");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("check-nominal-source-v1")
        .arg(&path)
        .output()
        .expect("run compiler");
    std::fs::remove_file(path).expect("remove program");
    output
}

fn accepts(source: &str) {
    let output = check(source);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}\n{source}");
}

fn refuses(source: &str, code: &str) {
    let output = check(source);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "accepted {source}");
    assert!(errors.contains(code), "{errors}\n{source}");
}

/// The name in atto-common-source and the file here of each locked unit.
fn locked_units() -> Vec<(String, PathBuf)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lock = std::fs::read_to_string(root.join("vendor/atto-stdlib/lock.json")).expect("lock");
    let values = |field: &str| -> Vec<String> {
        let start = format!("\"{field}\": \"");
        lock.lines()
            .filter_map(|line| line.trim().strip_prefix(&start))
            .map(|rest| rest.trim_end_matches([',', '"']).to_owned())
            .collect()
    };
    let (sources, outputs) = (values("source"), values("output"));
    assert_eq!(sources.len(), outputs.len());
    let names = sources.iter().map(|source| {
        let unit = source.strip_prefix("stdlib/").expect("a stdlib file");
        unit.strip_suffix(".atto")
            .expect("an .atto file")
            .to_owned()
    });
    names
        .zip(outputs.iter().map(|file| root.join(file)))
        .collect()
}

fn module_name(source: &str) -> Option<&str> {
    source.lines().find_map(|line| {
        let line = line.strip_prefix("pub ").unwrap_or(line);
        let rest = line.strip_prefix("define ")?;
        let rest = rest.strip_prefix("pub ").unwrap_or(rest);
        rest.strip_prefix("module ")?.split_whitespace().next()
    })
}

#[test]
fn every_locked_file_can_be_imported() {
    let units = locked_units();
    assert!(units.len() > 150, "only {} files in the lock", units.len());
    let mut refused = Vec::new();
    for (unit, file) in &units {
        let source = std::fs::read_to_string(file).expect("library file");
        let last = unit.rsplit('/').next().expect("a name").replace('-', "_");
        let module = module_name(&source).unwrap_or(&last);
        let program = format!(
            "import module {module} as library from \"atto.{unit}\";\npub fnc main(): int {{ return 42; }}\n"
        );
        let output = check(&program);
        if !output.status.success() {
            let why = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            refused.push((unit.clone(), why));
        }
    }
    let names: Vec<_> = refused.iter().map(|(unit, _)| unit.as_str()).collect();
    assert_eq!(names, UNSUPPORTED, "{refused:#?}");
}

#[test]
fn modules_functions_and_types_can_be_imported() {
    accepts(
        "import module map from \"atto.alloc/map\";\n\
         pub fnc main(): int { return 42; }\n",
    );
    accepts(
        "import fnc severity_name from \"atto.std/log\";\n\
         pub fnc main(): int { return severity_name(30) == \"INFO\" ? 42 : 1; }\n",
    );
    accepts(
        "import namespace log as rules from std.log;\n\
         pub fnc main(): int { return rules.enabled(40, 30) ? 42 : 1; }\n",
    );
}

/// A library name has dots, with or without quotes, for every kind of import.
#[test]
fn names_with_dots_can_be_imported() {
    accepts(
        "import module deque from alloc.deque;\n\
         import module collection from \"core.collection\";\n\
         import module tcp_policy from core.net.tcp_policy;\n\
         import fnc severity_name from std.log;\n\
         fnc last(mut collection.Back<int> items): int { return items.pop_back().unwrap(); }\n\
         pub fnc main(): int {\n\
           let mut deque.Deque items = deque.new_deque(4);\n\
           items.push_back(42);\n\
           if severity_name(30) != \"INFO\"; do return 1; fi\n\
           return last(borrow! items);\n\
         }\n",
    );
    for unit in ["core.missing", "\"core.missing\"", "core..num", "core"] {
        refuses(
            &format!("import module num from {unit};\npub fnc main(): int {{ return 42; }}\n"),
            "E_LI",
        );
    }
}

/// `deque` implements an interface of `collection`, which the program imports too.
#[test]
fn a_type_that_arrives_twice_stays_one_type() {
    accepts(
        "import module deque from \"atto.alloc/deque\";\n\
         import module collection from \"atto.core/collection\";\n\
         fnc last(mut collection.Back<int> items): int { return items.pop_back().unwrap(); }\n\
         pub fnc main(): int {\n\
           let mut deque.Deque items = deque.new_deque(4);\n\
           items.push_back(42);\n\
           return last(borrow! items);\n\
         }\n",
    );
}

#[test]
fn unknown_files_and_names_are_refused() {
    for unit in [
        "atto.core/missing",
        "atto.alloc/../core/num",
        "ores.core/num",
        "atto.map",
    ] {
        refuses(
            &format!("import module num from \"{unit}\";\npub fnc main(): int {{ return 42; }}\n"),
            "E_LIBRARY_PROFILE_UNSUPPORTED",
        );
    }
    refuses(
        "import fnc missing from \"atto.std/log\";\npub fnc main(): int { return missing(); }\n",
        "missing",
    );
}

#[test]
fn programs_that_read_and_write_files_compile() {
    let copy = include_str!("fixtures/files-v1/pass/copy.atto");
    assert!(copy.contains("from std.fs;"));
    accepts(copy);
}
