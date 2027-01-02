//! Programs can import every file of the shared library (atto-common-source) as
//! `"atto.<layer>/<name>"`. The library's guest programs check what the files do.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// Files that this compiler cannot compile yet.
const UNSUPPORTED: [&str; 1] = [
    // Units of measure exist only in the scalar compiler.
    "core/measure",
];

fn check(source: &str) -> Output {
    compile("check-nominal-source-v1", source)
}

fn compile(command: &str, source: &str) -> Output {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("atto-shared-import-{}-{id}.atto", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, source).expect("write program");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(command)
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

/// Accepts the program and makes native code for it.
fn emits(source: &str) {
    let output = compile("emit-hosted-nominal-object-v1", source);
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

/// The bare name is the name of the file, whatever its module is called
/// (atto-spec language/static-imports-v2.md, 2.3). `task { }` needs no import.
#[test]
fn std_task_has_its_own_name() {
    for (import, name) in [
        ("import task from std.task;", "task"),
        ("import task from \"std.task\";", "task"),
        ("import namespace task from std.task;", "task"),
        ("import ns task from std.task;", "task"),
        ("import task as tasks from std.task;", "tasks"),
        ("import module task_api from std.task;", "task_api"),
        ("import module task_api from \"atto.std/task\";", "task_api"),
        ("import module task_api from alloc.task;", "task_api"),
    ] {
        accepts(&format!(
            "{import}\n\
             fnc admit(mut {name}.GroupPolicy group): bool {{ return group.try_admit(1); }}\n\
             pub susp fnc main(): int {{\n\
               let mut {name}.GroupPolicy group = {name}.group_policy(1, 2);\n\
               val t = task<int> {{ return {name}.remaining_slots(0, 42); }};\n\
               if !admit(borrow! group); do return 1; fi\n\
               if !{name}.can_admit(1, 2) do return 2; fi\n\
               return await t;\n\
             }}\n"
        ));
    }
    accepts(
        "import fnc can_admit from std.task;\n\
         pub fnc main(): int { return can_admit(0, 4) ? 42 : 1; }\n",
    );
    // Another file whose module has its own name.
    accepts(
        "import path_posix from std.path_posix;\n\
         pub fnc main(): int { return path_posix.separator_code() == 47 ? 42 : 1; }\n",
    );
    accepts(include_str!("fixtures/tasks-v1/pass/library-policy.atto"));
}

/// Both names are the same file, so its class stays one type.
#[test]
fn std_task_and_alloc_task_are_one_file() {
    accepts(
        "import task from std.task;\n\
         import module task_api from alloc.task;\n\
         pub fnc main(): int {\n\
           let mut task_api.GroupPolicy group = task.group_policy(1, 2);\n\
           if group.try_admit(1) do return 42; fi\n\
           return 1;\n\
         }\n",
    );
}

#[test]
fn wrong_names_for_std_task_are_refused() {
    let main = "pub fnc main(): int { return task.can_admit(0, 4) ? 42 : 1; }";
    let other_name = "namespace selector does not match";
    for (import, code) in [
        ("", "unbound name task"),
        ("import task as tasks from std.task;", "unbound name task"),
        ("import tasks from std.task;", other_name),
        ("import task from std.tasks;", other_name),
    ] {
        refuses(&format!("{import}\n{main}\n"), code);
    }
    refuses(
        "import task from std.task;\npub fnc main(): int { return task.missing(0); }\n",
        "unknown imported member",
    );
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

#[test]
fn programs_that_get_web_pages_compile() {
    accepts(include_str!("fixtures/http-get-v1/page.atto"));
}

#[test]
fn only_the_library_calls_the_web_client_of_the_host() {
    refuses(
        "pub susp fnc main(): int {\n  val parts = await host_http.get(\"https://example.com/\");\n  return 42;\n}\n",
        "E_HOST_OPERATION: only atto.std/http can call host_http.get",
    );
    refuses(
        "import namespace http from std.http;\npub susp fnc main(): int {\n  val text = http.redirect_target(\"a\", \"b\");\n  return 42;\n}\n",
        "private",
    );
}

/// The proxy client of HTTP actors is in the same module and keeps its own rules.
#[test]
fn the_proxy_client_keeps_its_rules() {
    accepts(
        "import namespace http from std.http;\npub susp fnc main(): int {\n  val pool = http.configure_pool(\"http://127.0.0.1:1\", 1, 1, 1, 1, 1);\n  return 42;\n}\n",
    );
    accepts(include_str!("fixtures/http-get-v1/proxy.atto"));
    refuses(
        "import namespace http from std.http;\npub susp fnc main(): int {\n  val answer = http.request();\n  return 42;\n}\n",
        "HTTP client request requires an admitted suspendable HTTP actor",
    );
}

#[test]
fn write_lines_compiles_beside_tasks_and_library_streams() {
    let program = |other: &str| {
        format!(
            "import module stream from std.stream;\n{other}\n\
             pub susp fnc main(): int {{\n  \
             await stream.write_lines(stdio.in.stream(), stdio.out);\n  return 0;\n}}\n"
        )
    };
    emits(&program(""));
    emits(&program(
        "susp fnc other(): int { val t = task<int> { return 1; }; return await t; }",
    ));
    // The functions of the library file and the operation of the compiler in one program.
    emits(&program(
        "pub fnc first(): int { val s = stream.yielded<int>(3); return 1; }",
    ));
}

/// Until the native runtime has a web client, a program that needs one is refused, and does not
/// fail later at run time.
#[test]
fn native_programs_cannot_get_web_pages_yet() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(root.join("tests/fixtures/http-get-v1/page.atto"))
        .output()
        .expect("run compiler");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a native program got a web client"
    );
    assert!(
        errors.contains("E_CAPABILITY_UNAVAILABLE: http.get"),
        "{errors}"
    );
    assert!(output.stdout.is_empty());
}

/// The servers of HTTP actors have a response type of the same name, which needs no import.
#[test]
fn programs_name_the_response_of_the_library_through_the_module() {
    accepts(
        "import namespace http from std.http;\nsusp fnc page(): http.HttpResponse { return await http.get(\"https://example.com/\"); }\npub susp fnc main(): int {\n  val response = await page();\n  return response.status;\n}\n",
    );
    refuses(
        "import class HttpResponse from std.http;\npub fnc main(): int { return 42; }\n",
        "E_DUPLICATE_NAME",
    );
}

/// Which names each spelling binds (atto-spec language/static-imports-v2.md, 2.3).
#[test]
fn a_whole_library_file_has_its_short_and_full_name() {
    let program = |import: &str, name: &str| {
        format!("{import}\npub fnc main(): int {{ return {name}.max(42, 7); }}\n")
    };
    for (import, names) in [
        ("import namespace num from core.num;", ["num", "core.num"]),
        ("import ns num from core.num;", ["num", "core.num"]),
        ("import num from core.num;", ["num", "core.num"]),
        ("import num from 'core.num';", ["num", "core.num"]),
        ("import core.num;", ["num", "core.num"]),
        ("import core.num from core.num;", ["core.num"; 2]),
        ("import core.num as core.num;", ["core.num"; 2]),
        ("import namespace core.num;", ["core.num"; 2]),
        ("import ns core.num;", ["core.num"; 2]),
        ("import core.num as numbers;", ["numbers"; 2]),
        ("import namespace core.num as numbers;", ["numbers"; 2]),
        ("import * as numbers from core.num;", ["numbers"; 2]),
        ("import * as numbers from \"core.num\";", ["numbers"; 2]),
    ] {
        for name in ["num", "core.num", "numbers"] {
            let source = program(import, name);
            if names.contains(&name) {
                accepts(&source);
            } else {
                refuses(&source, "unbound name");
            }
        }
    }
    for (import, code) in [
        ("import core.nope;", "E_LIBRARY_PROFILE_UNSUPPORTED"),
        (
            "import * as num from core.nope;",
            "E_LIBRARY_PROFILE_UNSUPPORTED",
        ),
        ("import module core.num;", "E_LINK_IMPORT_SYNTAX"),
        ("import * from core.num;", "E_LINK_IMPORT_NAME"),
        ("import core.num from std.future;", "E_LINK_IMPORT_NAME"),
        (
            "import core.num;\nimport num from core.num;",
            "E_LINK_DUP_BINDING",
        ),
    ] {
        refuses(&program(import, "num"), code);
    }
}

/// The name of a file works in these spellings too when its module has another one.
#[test]
fn files_whose_module_has_another_name_can_be_imported_whole() {
    for (import, name) in [
        ("import std.task;", "task"),
        ("import std.task;", "std.task"),
        ("import namespace std.task;", "std.task"),
        ("import std.task as t;", "t"),
        ("import * as t from std.task;", "t"),
    ] {
        accepts(&format!(
            "{import}\n\
             pub susp fnc main(): int {{\n\
               val started = task<int> {{ return {name}.remaining_slots(0, 42); }};\n\
               return await started;\n\
             }}\n"
        ));
    }
    accepts(
        "import std.path_posix;\n\
         pub fnc main(): int { return std.path_posix.separator_code() == 47 ? 42 : 1; }\n",
    );
    refuses(
        "import std.task as t;\npub fnc main(): int { return task.remaining_slots(0, 42); }\n",
        "unbound name task",
    );
}

/// The libraries for asynchronous code, through the same spellings.
#[test]
fn async_libraries_can_be_imported_whole() {
    for (import, future, stream) in [
        (
            "import std.future;\nimport std.stream;",
            "future",
            "std.stream",
        ),
        (
            "import * as f from std.future;\nimport std.stream as s;",
            "f",
            "s",
        ),
    ] {
        emits(&format!(
            "{import}\n\
             fnc later(int x): Future<int> {{ return task<int> {{ return x; }}; }}\n\
             pub susp fnc main(): int {{\n\
               let mut List<Future<int>> started = [];\n\
               started.push(later(1));\n\
               val List<Result<int, Error>> out = await {future}.all_settled(take! started);\n\
               val Channel<int> ch = Channel.new<int>(1);\n\
               writech ch, 41;\n\
               ch.close();\n\
               val int sum = await {stream}.from_ch<int>(ch).fold<int>(0, |int a, int b| : int -> a + b);\n\
               return sum + out.length;\n\
             }}\n"
        ));
    }
}
