#[cfg(not(target_arch = "wasm32"))]
pub mod left_right_metadata;
// Host-only STOP ledger; no guest supervisor lowering.
#[allow(dead_code)]
mod actor_isolation_access_v1;
#[path = "../actor-aot/profile.rs"]
mod actor_profile;
mod backend;
mod callable_metadata_plan_v1;
mod closed_metadata_scalar_v1;
mod counted_static_ready;
#[cfg(target_has_atomic = "64")]
#[path = "../shared/counter_v1/mod.rs"]
mod counter;
mod coverage_v1;
pub mod critical_gate;
mod event_sourced_calls;
mod event_sourced_native;
mod event_sourced_reader;
mod frontend;
mod guarded_i32;
#[cfg(target_has_atomic = "64")]
mod hosted_counter;
#[path = "frontend/sequence_native.rs"]
mod sequence_frontend;
mod sequence_native;
// Internal analysis only; no guest parking lowering.
mod functional_pipelines;
mod http_actor_native;
mod index_declarations_v1;
mod index_nominal_v1;
mod index_scalar_cfg;
pub mod layout;
mod linked_native;
mod module_link;
mod module_names;
mod namespace_provider;
#[path = "frontend/nominal.rs"]
mod nominal_frontend;
mod nominal_native;
#[allow(dead_code)]
mod owned_region;
#[cfg(test)]
#[path = "frontend/reserved_names_test.rs"]
mod reserved_names_test;
#[allow(dead_code)]
mod result_int_parse_v1;
pub mod runtime_parking_effects;
// Host-only continuation lease; compiler guest lowering remains gated.
#[allow(dead_code)]
mod select_continuation_fence;
// Backend-local trusted host primitive; guest lowering pending.
mod owned_bytes_v1;
mod state_region;
#[allow(dead_code)]
mod supervisor_stop;
// Host-only proxy mailbox tickets; never guest-exposed or a transport ABI.
pub mod proxy_mailbox_ticket_v1;
pub mod proxy_receipt_gate_v1;
pub mod uhl1;
use orescranelift::{isolate, sha256};
use std::io::{Read, Write};

// Resolve source paths through openat directory descriptors with O_NOFOLLOW at
// EVERY component, not just the leaf. A symlink swap between path validation
// and open must not redirect compiler input outside the expected tree.
#[cfg(unix)]
fn open_source_file(path: &std::path::Path) -> Result<std::fs::File, String> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let mut directory = std::fs::File::open(if path.is_absolute() { "/" } else { "." })
        .map_err(|e| format!("source root: {e}"))?;
    let mut segments = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => segments.push(name),
            // No ambiguous escape or normalization through ".." is accepted.
            Component::ParentDir | Component::Prefix(_) => {
                return Err("source parent traversal is unsupported".into());
            }
        }
    }
    if segments.is_empty() {
        return Err("source file path is empty".into());
    }

    for (index, segment) in segments.iter().enumerate() {
        let name = CString::new(segment.as_bytes()).map_err(|_| "source path contains NUL")?;
        let final_component = index + 1 == segments.len();
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | if final_component {
                libc::O_NONBLOCK
            } else {
                libc::O_DIRECTORY
            };
        // SAFETY: directory is an owned live descriptor; name is a valid NUL-
        // terminated segment. File::from_raw_fd takes ownership of successful fd.
        let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            let error = std::io::Error::last_os_error();
            if final_component && error.raw_os_error() == Some(libc::ELOOP) {
                return Err("source must be a regular file (symlinks forbidden)".into());
            }
            return Err(format!("source path component denied: {error}"));
        }
        directory = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    if !directory.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("source must be a regular file".into());
    }
    Ok(directory)
}

#[cfg(not(unix))]
fn open_source_file(path: &std::path::Path) -> Result<std::fs::File, String> {
    if std::fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("source symlinks forbidden".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("source must be a regular file".into());
    }
    Ok(file)
}

fn has_pure_lane_syntax(source: &str) -> bool {
    source.contains("|>")
        || source.contains("<|")
        || [": int ->", ": i64 ->", ": int64 ->"]
            .iter()
            .any(|arrow| source.contains(arrow))
}

// Which completely parsed .atto sources use the linked scalar graph rather
// than the legacy single-function lane. Coverage applies the same choice.
fn selects_linked_lane(
    source: &str,
    functions: &[functional_pipelines::Fn],
    source_tuple_or_named: bool,
) -> bool {
    (source_tuple_or_named && functional_pipelines::requires_tuple_lowering(functions))
        || (!has_pure_lane_syntax(source)
            && (functions.len() > 1
                || functional_pipelines::requires_named_boolean_lowering(functions)
                // Keep the ordinary standalone scalar ABI and depth contract.
                // The alternate typed lane is needed only for forms outside
                // that grammar, not for a standalone depth-budget denial.
                || (functions.first().is_some_and(|f| f.params.is_empty())
                    && functional_pipelines::requires_named_integer_intrinsic_lowering(functions)
                    && frontend::parse(source)
                        .is_err_and(|error| error != "expression depth budget exceeded"))
                || functional_pipelines::requires_closed_conditional_lowering(functions)))
}

// Only trusted native scalar programs enter this ABI. Imported modules and
// standalone multi-function sources share exactly the same IR validator,
// checked call-status propagation and non-executing IR inspection path.
fn run_linked_native(
    mode: &str,
    values: &[i64],
    functions: &[functional_pipelines::Fn],
) -> Result<(), String> {
    if mode == "isolate" {
        return Err("E_LINK_ISOLATE_UNSUPPORTED".into());
    }
    if !matches!(mode, "check" | "ir" | "run") {
        return Err(
            "E_LINK_MODE_UNSUPPORTED: linked scalar graphs support check, ir, and run only".into(),
        );
    }
    linked_native::validate(functions)?;
    if mode == "check" {
        return Ok(());
    }
    if mode == "run" && !values.is_empty() {
        return Err("runtime argument count mismatch".into());
    }
    if mode == "ir" {
        print!("{}", linked_native::render_ir(functions)?);
        return Ok(());
    }
    let compiled = linked_native::compile(functions)?;
    println!("{}", compiled.run(&[])?);
    Ok(())
}

/// Compiles a program again with the files of its namespaces that declare the
/// names it uses without an import. Without such files `error` stands.
fn with_namespaces<T>(
    path: &std::path::Path,
    source: &str,
    error: String,
    compile: impl Fn(&str, &[functional_pipelines::LinkedUnit]) -> Result<T, String>,
) -> Result<T, String> {
    match module_link::load_with_namespaces(path, source) {
        Ok(None) => Err(error),
        Ok(Some(program)) => compile(&program.body, &program.units).map_err(|error| {
            let files: Vec<_> = program
                .siblings
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            format!("{error}\nalso read for the namespace: {}", files.join(", "))
        }),
        Err(other) => Err(format!(
            "{error}\nlooking for other files of the namespace: {other}"
        )),
    }
}

/// `--check SOURCE.atto --index FILE --index-unit UNIT [--compiler-git-sha SHA]`:
/// facts of a nominal source. The exit status is 0 if the compiler accepted it,
/// 1 if FILE says why not, and 2 if there is no FILE.
fn check_index(args: Vec<std::ffi::OsString>) -> Result<(), String> {
    let stop = |why: String| -> ! {
        eprintln!("orescranelift: {why}");
        std::process::exit(2)
    };
    let text: Vec<_> = args.iter().map(|arg| arg.to_str()).collect();
    let (path, facts, unit, revision) = match text[..] {
        [_, Some("--index"), _, Some("--index-unit"), Some(unit)] => (&args[0], &args[2], unit, None),
        [_, Some("--index"), _, Some("--index-unit"), Some(unit), Some("--compiler-git-sha"), Some(sha)]
            if sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            (&args[0], &args[2], unit, Some(sha))
        }
        _ => stop("usage: --check SOURCE.atto --index NEW_FILE --index-unit UNIT [--compiler-git-sha SHA]".into()),
    };
    let checked = (|| {
        let mut bytes = Vec::new();
        open_source_file(std::path::Path::new(path))?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1024 * 1024 {
            return Err("source exceeds 1 MiB limit".to_string());
        }
        let source = std::str::from_utf8(&bytes).map_err(|_| "source is not valid UTF-8")?;
        let checked = index_nominal_v1::check(std::path::Path::new(path), source, unit, revision)?;
        std::fs::File::create_new(facts)
            .and_then(|mut file| file.write_all(checked.0.as_bytes()))
            .map_err(|e| format!("index file: {e}"))?;
        Ok(checked.1)
    })();
    match checked {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(why),
        Err(why) => stop(why),
    }
}
fn run() -> Result<(), String> {
    let mut argv = std::env::args_os();
    let _ = argv.next();
    let mut mode = argv.next().ok_or(
        "usage: orescranelift run|run-traced|ir|isolate|check|emit-object|emit-hosted-text-object-v1|emit-hosted-http-actor-object-v1|emit-hosted-http-actor-inventory-v1|emit-hosted-nominal-object-v1|emit-fuzz-nominal-object-v1|emit-race-nominal-object-v1|emit-fuzz-race-nominal-object-v1|check-nominal-source-v1|print-actor-code-v1|check-source-http-graph-v1|emit-object-i32|emit-object-static-i32|emit-object-static-i32-scale|emit-object-u64|emit-object-strict|emit-attached-struct-object|emit-contextual-object|emit-durable-counter-object|emit-durable-scalar-object|emit-counted-static-ready-object|emit-sequence-object|emit-sequence-heap32-object-v1|emit-growing-array-object-v1 <file.atto|file.ores> [i64 args...] or hotload-capabilities",
    )?.into_string().map_err(|_| "invalid command mode encoding")?;
    // `--select-arms-v1 MODE FILE`: check portable static select arms first,
    // then treat the lowered scalar program like any other source.
    let select_arms = mode == "--select-arms-v1";
    if select_arms {
        mode = argv
            .next()
            .ok_or("usage: orescranelift --select-arms-v1 run|ir|check|emit-object <file.atto>")?
            .into_string()
            .map_err(|_| "invalid command mode encoding")?;
        if !matches!(mode.as_str(), "run" | "ir" | "check" | "emit-object") {
            return Err("E_SELECT_ARMS_MODE: expected run, ir, check or emit-object".into());
        }
    }
    if mode == "--emit-borrow-report" {
        let usage = "--emit-borrow-report SOURCE.atto... --out REPORT --compiler-git-sha SHA";
        let args = argv.collect::<Vec<_>>();
        let [sources @ .., out_flag, output, sha_flag, commit] = args.as_slice() else {
            return Err(usage.into());
        };
        let output = std::path::Path::new(output);
        if out_flag != "--out" || sha_flag != "--compiler-git-sha" || sources.is_empty() {
            return Err(usage.into());
        }
        // Every source is its own program. One that cannot be read stops the
        // command, and then there is no report.
        let mut report = String::new();
        for source in sources.iter().map(std::path::Path::new) {
            if source
                .extension()
                .is_none_or(|extension| extension != "atto")
            {
                return Err(usage.into());
            }
            let mut bytes = Vec::new();
            open_source_file(source)?
                .take(65537)
                .read_to_end(&mut bytes)
                .map_err(|err| err.to_string())?;
            let text = std::str::from_utf8(&bytes).map_err(|_| "invalid source UTF-8")?;
            if module_link::source_with_import_header(text)?.is_some() {
                return Err("borrow report currently requires a single-file source graph".into());
            }
            report += &nominal_frontend::borrow_report(
                text,
                source.to_str().ok_or("invalid source path")?,
                &orescranelift::sha256::hex_digest(&bytes),
                commit.to_str().ok_or("invalid compiler identity")?,
                "cranelift",
            )
            .map_err(|err| format!("{}: {err}", source.display()))?;
        }
        std::fs::File::create_new(output)
            .and_then(|mut file| file.write_all(report.as_bytes()))
            .map_err(|err| err.to_string())?;
        // Keep a report that covers only part of the source distinguishable
        // from a complete one without reading every row.
        let partial = report
            .lines()
            .filter(|row| row.contains("\"mirUnavailable\":"))
            .count();
        if partial != 0 {
            eprintln!(
                "partial borrow report: {partial} of {} functions have no ownership graph",
                report.lines().count()
            );
        }
        return Ok(());
    }
    if mode == "emit-native-actor-image-v1" {
        let usage =
            "emit-native-actor-image-v1 <source.atto> <new-object-file> [new-manifest-file]";
        let source = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let output = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let manifest = argv.next().map(std::path::PathBuf::from);
        if argv.next().is_some() || source.extension().is_none_or(|ext| ext != "atto") {
            return Err(usage.into());
        }
        let mut text = String::new();
        open_source_file(&source)?
            .take(65537)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        use orescranelift::actor_scalar_profile_v1::{emit_native_image, native_image_manifest};
        let object = emit_native_image(&text)?;
        let names = native_image_manifest(&text)?;
        // Nothing is created unless the whole image compiled. Never overwrite.
        let create = |path: &std::path::Path, bytes: &[u8]| {
            std::fs::File::create_new(path)
                .and_then(|mut file| file.write_all(bytes))
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        create(&output, &object)?;
        if let Some(path) = manifest {
            // Leave both files or neither.
            create(&path, names.as_bytes()).inspect_err(|_| {
                let _ = std::fs::remove_file(&output);
            })?;
        }
        return Ok(());
    }
    if mode == "emit-native-actor-interface-v1" {
        let usage =
            "emit-native-actor-interface-v1 <source.atto> <new-attoabi-file> <new-attoi-file>";
        let source = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let abi = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let interface = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        if argv.next().is_some() || source.extension().is_none_or(|ext| ext != "atto") {
            return Err(usage.into());
        }
        let mut text = String::new();
        open_source_file(&source)?
            .take(65537)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let files = orescranelift::actor_scalar_profile_v1::native_actor_interface(&text)?;
        let create = |path: &std::path::Path, text: &str| {
            std::fs::File::create_new(path)
                .and_then(|mut file| file.write_all(text.as_bytes()))
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        create(&abi, &files.attoabi)?;
        // Leave both files or neither.
        return create(&interface, &files.attoi).inspect_err(|_| {
            let _ = std::fs::remove_file(&abi);
        });
    }
    if mode == "emit-actor-bundle-v1" {
        let usage = "emit-actor-bundle-v1 <source.atto> <fresh-directory>";
        let source = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let dir = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        if argv.next().is_some() || source.extension().is_none_or(|ext| ext != "atto") {
            return Err(usage.into());
        }
        let mut text = String::new();
        open_source_file(&source)?
            .take(65537)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let plan = actor_profile::parse(&text)?;
        let program = frontend::parse(&plan.scalar())?;
        let object = backend::emit_object(&program)?;
        if object.is_empty() {
            return Err("E_EMPTY_ACTOR_OBJECT".into());
        }
        // Publish only after validation and code generation. Never overwrite a bundle.
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        for (name, bytes) in [
            ("receive.o", object),
            ("entry.rs", plan.entry().into_bytes()),
        ] {
            std::fs::File::create_new(dir.join(name))
                .and_then(|mut file| file.write_all(&bytes))
                .map_err(|e| format!("{name}: {e}"))?;
        }
        return Ok(());
    }
    if mode == "--venv-compiler-facts-v1" {
        if argv.next().is_some() {
            return Err("--venv-compiler-facts-v1 must be used alone".into());
        }
        let mut out = std::io::stdout().lock();
        writeln!(out, "atto-compiler-facts-v1\nbackend=cranelift\nversion={}\ncompiler_host_arch={}\ncompiler_host_os={}\noutput_family=scalar-jit-and-object-subset\nsource_commit=unverified\nartifact_sha256=unverified\nruntime_abi=unverified\nmemory_abi=unverified\nmemory_enforcement=unverified\nguest_aot=unverified\nguest_zero_gc=unverified\ncompiler_execution=not-authorized",
            env!("CARGO_PKG_VERSION"), std::env::consts::ARCH, std::env::consts::OS).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        return Ok(());
    }
    // An event-sourced durable actor as an object. A host links it and runs it with
    // src/main/cpp/oreslang/runtime/EventSourcedActorV1.hpp of atto-source.llvm.
    if mode == "--event-sourced-actor-v1" {
        let usage = "E_ARGS: --event-sourced-actor-v1 source.atto -o new-output.o";
        let arguments: Vec<_> = argv.map(std::path::PathBuf::from).collect();
        let [source, flag, output] = arguments.as_slice() else {
            return Err(usage.into());
        };
        if flag.as_os_str() != "-o" || source.extension().is_none_or(|ext| ext != "atto") {
            return Err(usage.into());
        }
        let mut text = String::new();
        open_source_file(source)?
            .take(65537)
            .read_to_string(&mut text)
            .map_err(|e| format!("E_INPUT: {e}"))?;
        let object = event_sourced_native::compile(&text)?;
        return std::fs::File::create_new(output)
            .and_then(|mut file| file.write_all(&object))
            .map_err(|e| format!("E_OUTPUT: {}: {e}", output.display()));
    }
    if mode == "--instrument-capabilities" {
        if argv.next().is_some() {
            return Err("--instrument-capabilities must be used alone".into());
        }
        return std::io::stdout()
            .lock()
            .write_all(coverage_v1::capabilities().as_bytes())
            .map_err(|e| e.to_string());
    }
    if mode == "emit-coverage-object-v1"
        || mode == "emit-coverage-nominal-object-v1"
        || mode == "emit-profile-nominal-object-v1"
        || mode == "emit-debug-nominal-object-v1"
        || mode == "emit-breakpoint-nominal-object-v1"
    {
        let breakpoints = mode == "emit-breakpoint-nominal-object-v1";
        let usage = if breakpoints {
            "emit-breakpoint-nominal-object-v1 <source.atto> <logical-unit>"
        } else {
            "emit-coverage-object-v1|emit-coverage-nominal-object-v1|emit-profile-nominal-object-v1|emit-debug-nominal-object-v1 <source.atto> <logical-unit> <new-map.json>"
        };
        let path = std::path::PathBuf::from(argv.next().ok_or(usage)?);
        let unit = argv.next().ok_or(usage)?.into_string().map_err(|_| usage)?;
        // The object with breakpoints has its table inside.
        let map_path = match breakpoints {
            true => None,
            false => Some(std::path::PathBuf::from(argv.next().ok_or(usage)?)),
        };
        if argv.next().is_some() || path.extension().is_none_or(|ext| ext != "atto") {
            return Err(usage.into());
        }
        let mut source = String::new();
        open_source_file(&path)?
            .take(65537)
            .read_to_string(&mut source)
            .map_err(|e| e.to_string())?;
        if source.len() > 65536 {
            return Err("source exceeds 64 KiB limit".into());
        }
        if mode == "emit-coverage-object-v1"
            && module_link::source_with_import_header(&source)?.is_some()
        {
            return Err("E_COVERAGE_UNSUPPORTED: imported modules are not instrumented".into());
        }
        let Some(map_path) = map_path else {
            let object = coverage_v1::emit_breakpoints(&path, &source, &unit)?;
            return std::io::stdout()
                .lock()
                .write_all(&object)
                .map_err(|e| e.to_string());
        };
        let (object, map) = if mode == "emit-coverage-nominal-object-v1" {
            coverage_v1::emit_nominal(&path, &source, &unit)?
        } else if mode == "emit-profile-nominal-object-v1" {
            coverage_v1::emit_calls(&path, &source, &unit)?
        } else if mode == "emit-debug-nominal-object-v1" {
            coverage_v1::emit_actor_sites(&path, &source, &unit)?
        } else {
            coverage_v1::emit(&source, &unit, |functions, named| {
                if selects_linked_lane(&source, functions, named) {
                    return Ok(());
                }
                match frontend::parse(&source) {
                    Err(_) if has_pure_lane_syntax(&source) => {
                        functional_pipelines::parse(&source).map(drop)
                    }
                    parsed => parsed.map(drop),
                }
            })?
        };
        // Never overwrite: a map belongs to exactly one object.
        std::fs::File::create_new(&map_path)
            .and_then(|mut file| file.write_all(map.as_bytes()))
            .map_err(|e| format!("{}: {e}", map_path.display()))?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // How atto-index asks every compiler for facts (its docs/FACTS_V1.md).
    if mode == "--check" {
        return check_index(argv.collect());
    }
    // Host-only declaration facts use the same bounded file admission as the
    // ordinary compiler, without creating executable code.
    if mode == "--index-facts-v1"
        || mode == "--index-nominal-facts-v1"
        || mode == "--index-call-graph-v1"
        || mode == "--index-cfg-v1"
    {
        let path = std::path::PathBuf::from(argv.next().ok_or("missing source file")?);
        let unit = argv
            .next()
            .ok_or("missing logical unit")?
            .into_string()
            .map_err(|_| "invalid logical unit encoding")?;
        if argv.next().is_some() {
            return Err("unexpected index arguments".into());
        }
        let mut bytes = Vec::new();
        open_source_file(&path)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1024 * 1024 {
            return Err("source exceeds 1 MiB limit".into());
        }
        let source = std::str::from_utf8(&bytes).map_err(|_| "source is not valid UTF-8")?;
        let facts = if mode == "--index-cfg-v1" {
            index_scalar_cfg::emit(source, &unit)?
        } else if mode == "--index-call-graph-v1" {
            index_declarations_v1::emit_call_graph(source, &unit)?
        } else if mode == "--index-nominal-facts-v1" {
            index_nominal_v1::emit(source, &unit)?
        } else {
            index_declarations_v1::emit(source, &unit)?
        };
        return std::io::stdout()
            .lock()
            .write_all(facts.as_bytes())
            .map_err(|e| e.to_string());
    }
    if mode == "emit-qualified-consumer-object-v1" || mode == "emit-portable-consumer-object-v1" {
        let mut bindings = Vec::new();
        for arg in argv {
            if bindings.len() == 8 {
                return Err("E_QUALIFIED_CONSUMER: binding budget".into());
            }
            bindings.push(arg.into_string().map_err(|_| "invalid binding encoding")?);
        }
        let mut bytes = Vec::new();
        std::io::stdin()
            .lock()
            .take(4097)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let source = std::str::from_utf8(&bytes).map_err(|_| "invalid UTF-8")?;
        let object = if mode == "emit-portable-consumer-object-v1" {
            linked_native::emit_portable_consumer(source, &bindings)?
        } else {
            linked_native::emit_qualified_consumer(source, &bindings)?
        };
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // Explicit trusted-host adapter. No file discovery, JIT or implicit imports.
    if mode == "emit-namespace-provider-object"
        || mode == "emit-qualified-provider-object-v1"
        || mode == "emit-portable-provider-object-v1"
    {
        let identity = if mode != "emit-namespace-provider-object" {
            let package = argv
                .next()
                .ok_or("missing package")?
                .into_string()
                .map_err(|_| "invalid package encoding")?;
            let version = argv
                .next()
                .ok_or("missing version")?
                .into_string()
                .map_err(|_| "invalid version encoding")?;
            Some((package, version))
        } else {
            None
        };
        let namespace = argv
            .next()
            .ok_or("missing namespace")?
            .into_string()
            .map_err(|_| "invalid namespace encoding")?;
        let symbol = argv
            .next()
            .ok_or("missing symbol")?
            .into_string()
            .map_err(|_| "invalid symbol encoding")?;
        let arity = match argv.next() {
            None => 0,
            Some(v) => {
                let v = v.into_string().map_err(|_| "invalid arity encoding")?;
                match v.as_str() {
                    "0" => 0,
                    "1" => 1,
                    "2" => 2,
                    "3" => 3,
                    "4" => 4,
                    _ => return Err("E_NAMESPACE_ARITY: invalid expected arity".into()),
                }
            }
        };
        if argv.next().is_some() {
            return Err("unexpected provider arguments".into());
        }
        let mut bytes = Vec::new();
        std::io::stdin()
            .lock()
            .take(4097)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 4096 {
            return Err("E_NAMESPACE_PROFILE: source budget".into());
        }
        let source = std::str::from_utf8(&bytes).map_err(|_| "invalid UTF-8")?;
        let object = match identity {
            Some((package, version)) if mode == "emit-portable-provider-object-v1" => {
                if arity != 0 {
                    return Err("E_NAMESPACE_ARITY: portable v1 requires zero arguments".into());
                }
                namespace_provider::compile_portable(
                    source, &package, &version, &namespace, &symbol,
                )?
            }
            Some((package, version)) => namespace_provider::compile_qualified(
                source, &package, &version, &namespace, &symbol, arity,
            )?,
            None => namespace_provider::compile_arity(source, &namespace, &symbol, arity)?,
        };
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "hotload-capabilities" {
        if argv.next().is_some() {
            return Err("hotload-capabilities accepts no source or guest arguments".into());
        }
        println!(
            "{}",
            uhl1::query(uhl1::ABI_VERSION).map_err(|_| "unsupported UHL-1 interface version")?
        );
        return Ok(());
    }
    if mode == "emit-hosted-stdio-object-v1" {
        let path = std::path::PathBuf::from(argv.next().ok_or("missing source file")?);
        if argv.next().is_some() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_HOSTED_STDIO_PROFILE: expected .atto and no args".into());
        }
        let mut bytes = Vec::new();
        open_source_file(&path)?
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16384 {
            return Err("E_HOSTED_STDIO_PROFILE: source budget".into());
        }
        let source = std::str::from_utf8(&bytes).map_err(|_| "invalid UTF-8")?;
        let object = backend::emit_hosted_stdio_object(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // Explicit closed metadata profile. No general parser or JIT fallback.
    if mode == "emit-metadata-scalar-object-v1" {
        let path = std::path::PathBuf::from(argv.next().ok_or("E_METADATA_CLOSED")?);
        if argv.next().is_some() || path.extension().and_then(|s| s.to_str()) != Some("atto") {
            return Err("E_METADATA_CLOSED".into());
        }
        let mut bytes = Vec::new();
        open_source_file(&path)?
            .take(4097)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "E_METADATA_CLOSED")?;
        let functions = closed_metadata_scalar_v1::parse(text)?;
        let object = linked_native::emit_metadata_closed_object(&functions)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // AOT may never silently fall back to the in-process stage-0 JIT.
    if mode == "aot" || mode == "full-aot" {
        return Err("full AOT executable linking is not implemented by the Cranelift scalar backend; refusing JIT fallback".into());
    }
    if !matches!(
        mode.as_str(),
        "run"
            | "run-traced"
            | "ir"
            | "isolate"
            | "check"
            | "emit-object"
            | "emit-hosted-text-object-v1"
            | "emit-hosted-http-actor-object-v1"
            | "emit-hosted-http-actor-inventory-v1"
            | "emit-hosted-nominal-object-v1"
            | "emit-fuzz-nominal-object-v1"
            | "emit-race-nominal-object-v1"
            | "emit-fuzz-race-nominal-object-v1"
            | "check-source-http-graph-v1"
            | "check-nominal-source-v1"
            | "print-actor-code-v1"
            | "emit-object-u64"
            | "emit-object-i32"
            | "emit-object-static-i32"
            | "emit-object-static-i32-scale"
            | "emit-object-strict"
            | "emit-attached-struct-object"
            | "emit-contextual-object"
            | "emit-durable-counter-object"
            | "emit-durable-scalar-object"
            | "emit-counted-static-ready-object"
            | "emit-sequence-object"
            | "emit-sequence-heap32-object-v1"
            | "emit-growing-array-host-backed-v1"
            | "emit-growing-array-object-v1"
    ) {
        return Err("usage: orescranelift run|run-traced|ir|isolate|check|emit-object|emit-hosted-text-object-v1|emit-hosted-http-actor-object-v1|emit-hosted-http-actor-inventory-v1|emit-hosted-nominal-object-v1|emit-fuzz-nominal-object-v1|emit-race-nominal-object-v1|emit-fuzz-race-nominal-object-v1|check-nominal-source-v1|print-actor-code-v1|check-source-http-graph-v1|emit-object-i32|emit-object-static-i32|emit-object-static-i32-scale|emit-object-u64|emit-object-strict|emit-attached-struct-object|emit-contextual-object|emit-durable-counter-object|emit-durable-scalar-object|emit-counted-static-ready-object|emit-sequence-object|emit-sequence-heap32-object-v1|emit-growing-array-host-backed-v1|emit-growing-array-object-v1 <file.atto|file.ores> [i64 args...] or hotload-capabilities".into());
    }
    let path = std::path::PathBuf::from(argv.next().ok_or("missing source file")?);
    // The stage-0 JIT ABI takes at most four i64 arguments. Reject surplus
    // argv BEFORE opening files, parsing source or allocating executable
    // memory. Reading at most five elements also avoids collecting an
    // unbounded attacker-supplied argument vector.
    let supplied: Vec<std::ffi::OsString> = argv.by_ref().take(5).collect();
    if matches!(
        mode.as_str(),
        "ir" | "check"
            | "emit-object"
            | "emit-hosted-text-object-v1"
            | "emit-hosted-http-actor-object-v1"
            | "emit-hosted-http-actor-inventory-v1"
            | "emit-hosted-nominal-object-v1"
            | "emit-fuzz-nominal-object-v1"
            | "emit-race-nominal-object-v1"
            | "emit-fuzz-race-nominal-object-v1"
            | "check-source-http-graph-v1"
            | "check-nominal-source-v1"
            | "print-actor-code-v1"
            | "emit-object-u64"
            | "emit-object-i32"
            | "emit-object-static-i32"
            | "emit-object-static-i32-scale"
            | "emit-object-strict"
            | "emit-attached-struct-object"
            | "emit-contextual-object"
            | "emit-durable-counter-object"
            | "emit-durable-scalar-object"
            | "emit-sequence-object"
            | "emit-sequence-heap32-object-v1"
            | "emit-growing-array-host-backed-v1"
            | "emit-growing-array-object-v1"
    ) && !supplied.is_empty()
    {
        return Err("ir/check mode does not accept runtime arguments".into());
    }
    if supplied.len() > 4 {
        return Err("too many runtime arguments".into());
    }
    // Parse all guest numeric values before reading source or allocating JIT
    // memory; OsString rejects non-UTF-8 without panicking the CLI iterator.
    let values = supplied
        .into_iter()
        .map(|v| {
            v.to_str()
                .ok_or_else(|| "invalid i64 argument".to_owned())?
                .parse::<i64>()
                .map_err(|_| "invalid i64 argument".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let file = open_source_file(&path)?;
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("source exceeds 1 MiB limit".into());
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| "source is not valid UTF-8")?;
    let lowered;
    let source = if select_arms {
        lowered = select_arms_v1::lower(source)?;
        &lowered
    } else {
        source
    };
    if matches!(
        mode.as_str(),
        "emit-hosted-nominal-object-v1"
            | "emit-fuzz-nominal-object-v1"
            | "emit-race-nominal-object-v1"
            | "emit-fuzz-race-nominal-object-v1"
            | "check-source-http-graph-v1"
            | "check-nominal-source-v1"
            | "print-actor-code-v1"
    ) {
        if path.extension().and_then(|extension| extension.to_str()) != Some("atto") {
            return Err("E_NOMINAL_SOURCE: canonical .atto source required".into());
        }
        let (body, imports) = if let Some(header) = module_link::source_with_import_header(source)?
        {
            module_link::load_nominal_linked_units(&path, header)?
        } else {
            (source.to_owned(), Vec::new())
        };
        if mode == "check-nominal-source-v1" {
            return nominal_frontend::check(&body, &imports).or_else(|error| {
                with_namespaces(&path, source, error, |body, units| {
                    nominal_frontend::check(body, units)
                })
            });
        }
        let parsed = |body: &str, units: &[functional_pipelines::LinkedUnit]| {
            let program = nominal_frontend::parse(body, units)?;
            Ok::<_, String>((program, event_sourced_native::sources(units)?))
        };
        let (program, actors) = parsed(&body, &imports)
            .or_else(|error| with_namespaces(&path, source, error, parsed))?;
        if mode == "check-source-http-graph-v1" {
            if !program.root_suspends || program.actors.is_empty() {
                return Err(
                    "E_HTTP_SOURCE_GRAPH: expected source supervisor and actor declarations".into(),
                );
            }
            for actor in &program.actors {
                if actor.function >= program.functions.len()
                    || actor.name.is_empty()
                    || (actor.unary && (actor.serial || actor.isolated))
                {
                    return Err("E_HTTP_SOURCE_GRAPH: invalid actor metadata".into());
                }
            }
            return Ok(());
        }
        if mode == "print-actor-code-v1" {
            print!("{}", nominal_native::actor_code(&program)?);
            print!("{}", nominal_frontend::actor_messages(&program));
            return Ok(());
        }
        let (coverage, arrays) = match mode.as_str() {
            "emit-fuzz-nominal-object-v1" => (true, false),
            "emit-race-nominal-object-v1" => (false, true),
            "emit-fuzz-race-nominal-object-v1" => (true, true),
            _ => (false, false),
        };
        let object = nominal_native::emit_hooked(&program, coverage, arrays, |module| {
            if program.uses_durable_calls || !actors.is_empty() {
                event_sourced_native::add_to_program(module, &actors)?;
            }
            Ok(())
        })?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if matches!(
        mode.as_str(),
        "emit-hosted-http-actor-object-v1" | "emit-hosted-http-actor-inventory-v1"
    ) {
        if path.extension().and_then(|extension| extension.to_str()) != Some("atto") {
            return Err("E_HTTP_ACTOR_PROFILE: canonical .atto source required".into());
        }
        let (body, units) = if let Some(header) = module_link::source_with_import_header(source)? {
            module_link::load_linked_units(&path, header)?
        } else {
            (source.to_owned(), Vec::new())
        };
        let modules = units
            .iter()
            .map(|unit| {
                if unit.kind != functional_pipelines::LinkedImportKind::Module
                    || unit.compiler_owned
                    || !unit.imports.is_empty()
                {
                    return Err(
                        "E_HTTP_ACTOR_PROFILE: expected a declared response module".to_owned()
                    );
                }
                Ok(frontend::http_actor::SourceModule {
                    exported_name: &unit.exported_name,
                    local_name: &unit.local_name,
                    expected_namespace: unit.expected_namespace.as_deref(),
                    source: &unit.source,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let actor = frontend::http_actor::parse(&body, &modules)?;
        let object =
            http_actor_native::emit(&actor, mode == "emit-hosted-http-actor-inventory-v1")?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-hosted-text-object-v1" {
        if path.extension().and_then(|extension| extension.to_str()) != Some("atto") {
            return Err("E_LINK_TEXT_AOT_PROFILE: canonical .atto source required".into());
        }
        let functions = if let Some(header) = module_link::source_with_import_header(source)? {
            module_link::parse(&path, header)?
        } else if let Some(functions) = functional_pipelines::parse_cli_file_modules(source)? {
            functions
        } else {
            functional_pipelines::parse_cli_hosted_text(source)?
        };
        let object = linked_native::emit_hosted_text_object(&functions)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|error| error.to_string());
    }
    // Explicit hosted profile. Only a closed counter graph may use its
    // bounded stdout and worker operations. Other imports still go through
    // the scalar envelope and package-authorized linker below.
    #[cfg(target_has_atomic = "64")]
    if matches!(mode.as_str(), "check" | "run" | "ir")
        && path.extension().and_then(|x| x.to_str()) == Some("atto")
        && (source.contains("sharded_counter") || source.contains("counter_math"))
        && let Some(program) = counter::compile(source)?
    {
        if !values.is_empty() {
            return Err("counter main takes no arguments".into());
        }
        return hosted_counter::command(&program, &mode);
    }
    if mode == "emit-growing-array-host-backed-v1" {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_SEQUENCE_PROFILE: expected .atto and no arguments".into());
        }
        let object = sequence_native::emit_growing_host(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-growing-array-object-v1" {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_SEQUENCE_PROFILE: expected .atto and no arguments".into());
        }
        let object = sequence_native::emit_growing(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-sequence-object" || mode == "emit-sequence-heap32-object-v1" {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_SEQUENCE_PROFILE: expected .atto and no arguments".into());
        }
        let object = sequence_native::emit(source, mode == "emit-sequence-heap32-object-v1")?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if matches!(mode.as_str(), "run" | "check" | "ir" | "emit-object")
        && source.contains("Regex")
        && source.contains("regex!")
    {
        frontend::validate_source_envelope(source)?;
        if let Some(plan) = backend::regex_guest::plan::try_plan(source)? {
            return backend::regex_guest::command(&plan, &mode, &values);
        }
    }
    if frontend::native_readonly::selected(source) {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_NATIVE_READONLY: expected .atto and zero runtime arguments".into());
        }
        let plan = backend::parse_readonly_plan(source)?;
        return match mode.as_str() {
            "check" => Ok(()),
            "ir" => {
                print!("{}", backend::readonly_plan_ir(&plan)?);
                Ok(())
            }
            "run" => {
                println!("{}", backend::compile_readonly_plan(&plan)?.run(&[])?);
                Ok(())
            }
            "emit-object" => {
                let object = backend::emit_readonly_plan(&plan)?;
                std::io::stdout()
                    .lock()
                    .write_all(&object)
                    .map_err(|e| e.to_string())
            }
            _ => Err("E_NATIVE_READONLY: unsupported command mode".into()),
        };
    }
    if mode == "emit-counted-static-ready-object" {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_COUNTED_STATIC_READY: expected .atto and no runtime arguments".into());
        }
        frontend::validate_source_envelope(source)?;
        let program = counted_static_ready::compile(source)?;
        let object = backend::emit_object(&program)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // Strict AOT admission is isolated from ordinary and linked-native dispatch.
    // Never emit bytes until the complete source proof has succeeded.
    if mode == "emit-contextual-object" {
        if !values.is_empty() || path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_CONTEXT_PROFILE: expected .atto and no runtime arguments".into());
        }
        let object = backend::compile_contextual_object(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-attached-struct-object" {
        if path.extension().and_then(|x| x.to_str()) != Some("atto") {
            return Err("E_STRUCT_PROFILE: expected .atto source".into());
        }
        let object = backend::compile_attached_struct_object(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if matches!(
        mode.as_str(),
        "emit-object-i32" | "emit-object-static-i32" | "emit-object-static-i32-scale"
    ) {
        if path.extension().and_then(|ext| ext.to_str()) != Some("atto") {
            return Err("E_CHECKED_I32_SOURCE: expected .atto".into());
        }
        if mode == "emit-object-static-i32-scale" && !values.is_empty() {
            return Err("E_CHECKED_I32_SOURCE: expected no runtime arguments".into());
        }
        let object = if mode == "emit-object-static-i32-scale" {
            guarded_i32::emit_scale(source)?
        } else {
            guarded_i32::emit(source, mode == "emit-object-static-i32")?
        };
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-object-u64" {
        let object = backend::compile_unsigned_object(source)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if mode == "emit-object-strict" {
        let parsed = frontend::parse_verified_strict_i64(source)?;
        let object = backend::emit_object(&parsed)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    // Complete typed placement grammar, retaining the shared source envelope.
    if matches!(mode.as_str(), "run" | "ir" | "check" | "emit-object")
        && ((source.contains("Storage") && source.contains("RawPointer"))
            || (source.contains("struct") && source.contains("constructor")))
        && let Ok(plan) = backend::parse_placement_plan(source)
    {
        return backend::placement_command(&plan, &mode, &values);
    }
    // Imported and standalone multi-function scalar graphs use separate
    // checked native functions. Legacy single-main and strict pure-pipeline
    // paths continue to lower to the stage-0 scalar Program shape.
    frontend::validate_source_envelope(source)?;
    if mode == "emit-durable-counter-object" || mode == "emit-durable-scalar-object" {
        if path.extension().and_then(|ext| ext.to_str()) != Some("atto") {
            return Err("E_DURABLE_COUNTER_ACTOR_ABI: expected .atto".into());
        }
        let object = if mode == "emit-durable-scalar-object" {
            backend::emit_durable_scalar_object(source)?
        } else {
            backend::emit_durable_counter_object(source)?
        };
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Some(functions) = functional_pipelines::parse_cli_file_modules(source)?
    {
        return run_linked_native(&mode, &values, &functions);
    }
    if path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Some(functions) = functional_pipelines::parse_cli_overflow_linked_native(source)?
    {
        if mode == "emit-object" {
            let object = linked_native::emit_closed_object(&functions)?;
            return std::io::stdout()
                .lock()
                .write_all(&object)
                .map_err(|e| e.to_string());
        }
        return run_linked_native(&mode, &values, &functions);
    }
    // This is a closed, validated scalar graph, not the imported-module
    // cache/JIT lane. The entire object is built before any bytes are written.
    if mode == "emit-object"
        && path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Some(functions) = functional_pipelines::parse_cli_conditional_linked_native(source)?
    {
        let object = linked_native::emit_closed_object(&functions)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    let generic_program = functional_pipelines::parse_generic_identity(source)?;
    if generic_program.is_some() && !matches!(mode.as_str(), "check" | "ir" | "run" | "emit-object")
    {
        return Err("E_GENERIC_MODE_UNSUPPORTED".into());
    }
    if generic_program.is_none()
        && path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Some(functions) = functional_pipelines::parse_named_recursive(source)?
    {
        return run_linked_native(&mode, &values, &functions);
    }
    if let Some(linked_source) = module_link::source_with_import_header(source)? {
        // Module graphs must not enter the experimental host-mediated
        // TenantVM isolate lane, even before reading imported source files.
        if mode == "isolate" {
            return Err("E_LINK_ISOLATE_UNSUPPORTED".into());
        }
        let functions = module_link::parse(&path, linked_source)?;
        if mode == "emit-object" {
            // The resolved scalar import graph is complete. Apply the same
            // checked native ABI used by standalone closed scalar graphs.
            linked_native::validate(&functions)?;
            let object = linked_native::emit_closed_object(&functions)?;
            return std::io::stdout()
                .lock()
                .write_all(&object)
                .map_err(|e| e.to_string());
        }
        return run_linked_native(&mode, &values, &functions);
    }
    // A valid standalone multi-function .atto translation unit must reach the
    // same real native call ABI used by imported public helpers, even when its
    // expressions happen to be safe to inline. The legacy pure-pipeline
    // expander is retained for single-function compatibility only.
    //
    // Parse the *entire* restricted source before choosing this path: lexical
    // counts of "fnc" (including strings/comments) cannot grant JIT admission.
    // Any linked-native validation failure is returned by run_linked_native;
    // it may never fall back to an inliner or a different semantic profile.
    // Keep explicit pipe/inline-arrow syntax on the existing pure pipeline lane.
    // Retain bounded scalar admission diagnostics, and the reason why int / int
    // is refused, only if all existing fallback lanes reject. This is diagnostic-only: never grant admission,
    // suppress successful fallback, or raise a parser resource limit.
    let mut linked_error = None;
    if generic_program.is_none()
        && path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Ok((functions, source_tuple_or_named)) =
            functional_pipelines::parse_cli_linked_native(source).inspect_err(|reason| {
                if matches!(
                    reason.as_str(),
                    "E_PIPE_SOURCE_LIMIT"
                        | "E_PIPE_TOKEN_LIMIT"
                        | "E_PIPE_FUNCTION_LIMIT"
                        | frontend::INT_DIVISION
                ) {
                    linked_error = Some(reason.clone());
                }
            })
        && selects_linked_lane(source, &functions, source_tuple_or_named)
    {
        // Closed standalone graphs may use the same fully validated object
        // emitter as conditional-return graphs.
        if mode == "emit-object" {
            // Named scalar calls share the checked binder/emitter with JIT.
            // Retain the existing source tuple/pattern AOT boundary.
            if source_tuple_or_named && functional_pipelines::contains_tuple_for_aot(&functions) {
                return Err("E_LINK_MODE_UNSUPPORTED: tuple AOT is not qualified".into());
            }
            let object = linked_native::emit_closed_object(&functions)?;
            return std::io::stdout()
                .lock()
                .write_all(&object)
                .map_err(|e| e.to_string());
        }
        // Tuple patterns require native SSA temporaries, including discards.
        return run_linked_native(&mode, &values, &functions);
    }
    if generic_program.is_none()
        && let Some(library) = frontend::scalar_library::parse_if_library(source)?
    {
        return match mode.as_str() {
            "check" => Ok(()),
            "ir" => {
                let (ir, _) = library.compile(false)?;
                print!("{ir}");
                Ok(())
            }
            "emit-object" => {
                let (_, bytes) = library.compile(true)?;
                std::io::stdout()
                    .lock()
                    .write_all(&bytes)
                    .map_err(|e| e.to_string())
            }
            _ => Err("E_LIBRARY_NO_ENTRY: named library requires native object linking".into()),
        };
    }
    let parsed = if let Some(program) = generic_program {
        program
    } else {
        match frontend::parse(source) {
            Ok(program) => program,
            Err(original) if has_pure_lane_syntax(source) => {
                // The independent pure parser must share the outer admission gates.
                frontend::validate_source_envelope(source)?;
                functional_pipelines::parse(source)
                    .map_err(|reason| format!("{reason} (stage-0: {original})"))?
            }
            Err(original) => {
                return Err(match linked_error {
                    Some(reason) => format!("{reason} (stage-0: {original})"),
                    None => original,
                });
            }
        }
    };
    // Parser-only admission: never create a JIT module, write CLIF or execute.
    // A successful check is NOT a native compilation or guest-execution receipt.
    if mode == "check" {
        return Ok(());
    }
    if mode == "emit-object" {
        let object = backend::emit_object(&parsed)?;
        return std::io::stdout()
            .lock()
            .write_all(&object)
            .map_err(|e| e.to_string());
    }
    if matches!(mode.as_str(), "run" | "run-traced") && values.len() != parsed.parameters.len() {
        return Err("runtime argument count mismatch".into());
    }
    if mode == "isolate" && (parsed.parameters.len() != 2 || values.len() != 2) {
        return Err(
            "isolate mode expects a two-argument (old, delta) entry and two tenant deltas".into(),
        );
    }
    // IR inspection must not allocate/finalize executable JIT memory.
    if mode == "ir" {
        print!("{}", backend::render_ir(&parsed)?);
        return Ok(());
    }
    let compiled = backend::compile(&parsed)?;
    if mode == "isolate" {
        // Experimental *trusted* native scalar VM entry. The source must
        // accept (old, delta) i64; this is NOT a sandbox or actor scheduler.
        let vm = isolate::OresVM::new(2)?;
        let a = vm.create_tenant_vm("tenant-a", 1, 1)?;
        let b = vm.create_tenant_vm("tenant-b", 1, 1)?;
        vm.start(&a)?;
        vm.start(&b)?;
        let actor_a = vm.register_actor(&a, 1)?;
        let actor_b = vm.register_actor(&b, 1)?;
        // Ledger-only operation leases; no physical I/O is registered here.
        let pin_a = vm.pin_operation(&a, &actor_a)?;
        let pin_b = vm.pin_operation(&b, &actor_b)?;
        let before_a = vm.snapshot(&a)?;
        let before_b = vm.snapshot(&b)?;
        if before_a.phase != isolate::Phase::Running
            || before_b.phase != isolate::Phase::Running
            || before_a.generation == before_b.generation
            || before_a.actors != 1
            || before_b.actors != 1
            || before_a.active_pins != 1
            || before_b.active_pins != 1
            || before_a.active_guest_calls != 0
            || before_b.active_guest_calls != 0
        {
            return Err("isolate tenant admission receipt mismatch".into());
        }
        let left = compiled.run_for_isolate(&vm, &a, values[0])?;
        let right = compiled.run_for_isolate(&vm, &b, values[1])?;
        if vm.snapshot(&a)?.scalar_state != left || vm.snapshot(&b)?.scalar_state != right {
            return Err("compiled scalar guest state leaked between tenants".into());
        }
        vm.retire_operation(&a, &actor_a, &pin_a)?;
        vm.retire_operation(&b, &actor_b, &pin_b)?;
        vm.retire_actor(&a, &actor_a)?;
        vm.retire_actor(&b, &actor_b)?;
        vm.begin_shutdown(&a)?;
        vm.complete_shutdown(&a)?;
        vm.destroy(&a)?;
        vm.begin_shutdown(&b)?;
        vm.complete_shutdown(&b)?;
        vm.destroy(&b)?;
        println!("{left} {right}");
    } else if mode == "run-traced" {
        let (result, spans) = compiled.run_traced(&values);
        for span in spans {
            eprintln!(
                "trace span {} parent={} operation={:?}",
                span.id, span.parent, span.operation
            );
        }
        println!("{}", result?);
    } else {
        println!("{}", compiled.run(&values)?);
    }
    Ok(())
}
// Explicit opt-in host-native one-entry object session. No persistent cache,
// external package linkage, or JIT fallback. No guest API.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectObservationMetadata {
    pub generation: u64,
    pub compiled: u64,
    pub reused: u64,
    pub retained: u64,
    pub partitions: u64,
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct ObjectObservation(std::sync::Arc<left_right_metadata::Store<3>>);
#[cfg(not(target_arch = "wasm32"))]
impl ObjectObservation {
    pub fn read(&self, slot: usize) -> Option<ObjectObservationMetadata> {
        if slot >= 2 {
            return None;
        }
        let s = self.0.read(slot)?;
        Some(ObjectObservationMetadata {
            generation: s.revision(),
            compiled: s.lookup(1).unwrap_or(0),
            reused: s.lookup(2).unwrap_or(0),
            retained: s.lookup(3).unwrap_or(0),
            partitions: s.lookup(4).unwrap_or(0),
        })
    }
    fn prepare(&self) -> Result<left_right_metadata::Snapshot, String> {
        use left_right_metadata::Step;
        if !matches!(self.0.step(), Step::Idle | Step::Repaired) {
            return Err("E_INCREMENTAL_OBJECT: observation repair pending".into());
        }
        let token = self
            .0
            .read(2)
            .ok_or("E_INCREMENTAL_OBJECT: observation ticket exhausted")?;
        if token.revision() == u64::MAX {
            return Err("E_INCREMENTAL_OBJECT: observation revision exhausted".into());
        }
        Ok(token)
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct IncrementalObjectSession {
    prior: Option<(String, Vec<u8>)>,
    observation: Option<ObjectObservation>,
}
#[cfg(not(target_arch = "wasm32"))]
impl IncrementalObjectSession {
    pub fn observed() -> (Self, ObjectObservation) {
        let reader = ObjectObservation(std::sync::Arc::new(
            left_right_metadata::Store::new(0, [(0, 0); 4]).expect("valid initial table"),
        ));
        (
            Self {
                observation: Some(reader.clone()),
                ..Self::default()
            },
            reader,
        )
    }
    pub fn build(&mut self, source: &str, cold: bool) -> Result<(Vec<u8>, bool), String> {
        self.build_checked(source, cold, |_| Ok(()))
    }
    /// Trusted host validation, including on warm hits, before cache/receipt
    /// commit. A rejected candidate changes neither.
    pub fn build_checked(
        &mut self,
        source: &str,
        cold: bool,
        validate: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<(Vec<u8>, bool), String> {
        let token = self
            .observation
            .as_ref()
            .map(ObjectObservation::prepare)
            .transpose()?;
        let cached = self
            .prior
            .as_ref()
            .filter(|(old, _)| !cold && old == source);
        let hit = cached.is_some();
        let bytes = if let Some((_, bytes)) = cached {
            bytes.clone()
        } else {
            backend::emit_object(&frontend::parse(source)?)?
        };
        validate(&bytes)?;
        const BUDGET: usize = 16 * 1024 * 1024;
        let retained = source.len().saturating_add(bytes.len()) <= BUDGET;
        if !hit {
            self.prior = if retained {
                Some((source.to_owned(), bytes.clone()))
            } else {
                None
            };
        }
        if let (Some(reader), Some(token)) = (&self.observation, token) {
            let table = [
                (1, u64::from(!hit)),
                (2, u64::from(hit)),
                (3, u64::from(retained)),
                (4, 1),
            ];
            assert_eq!(
                reader.0.publish(&token, table),
                left_right_metadata::Publish::Published
            );
        }
        Ok((bytes, hit))
    }
}
// Portable check-only profile; no generated artifacts or legacy error-text parsing.
fn portable_jsonl(args: &[std::ffi::OsString]) -> i32 {
    fn failure(code: &str, phase: &str, message: &str) -> i32 {
        eprintln!(
            "{{\"schemaVersion\":1,\"code\":\"{code}\",\"severity\":\"error\",\"phase\":\"{phase}\",\"message\":\"{message}\",\"subject\":null,\"primary\":null,\"related\":[],\"fixes\":[]}}"
        );
        2
    }
    let unsupported = || {
        failure(
            "ATTO-E-CAPABILITY-UNSUPPORTED",
            "capability",
            "Portable diagnostic mapping unavailable in this closed scalar profile.",
        )
    };
    let io = || failure("ATTO-E-IO", "io", "Source input unavailable.");
    if args.len() != 3 || args[1] != "--check" {
        return unsupported();
    }
    let path = std::path::Path::new(&args[2]);
    let Some(file) = path.file_name().and_then(|s| s.to_str()) else {
        return io();
    };
    let Some(stem) = file.strip_suffix(".atto") else {
        return io();
    };
    let mut b = stem.bytes();
    if stem.len() > 128
        || !b
            .next()
            .is_some_and(|x| x.is_ascii_alphabetic() || x == b'_')
        || !b.all(|x| x.is_ascii_alphanumeric() || x == b'_')
    {
        return io();
    }
    let Ok(input) = open_source_file(path) else {
        return io();
    };
    let mut source = String::new();
    if input
        .take(1024 * 1024 + 1)
        .read_to_string(&mut source)
        .is_err()
        || source.len() > 1024 * 1024
        || source.starts_with('\u{feff}')
        || source.contains('\0')
    {
        return io();
    }
    match frontend::portable_check(&source) {
        frontend::PortableCheck::Accepted(program) => match backend::emit_object(&program) {
            Ok(_) => 0,
            Err(_) => unsupported(),
        },
        frontend::PortableCheck::Unsupported => unsupported(),
        frontend::PortableCheck::Unresolved { subject, start } => {
            let end = start + subject.len();
            eprintln!(
                "{{\"schemaVersion\":1,\"code\":\"ATTO-E-NAME-UNRESOLVED\",\"severity\":\"error\",\"phase\":\"resolve\",\"message\":\"Cannot resolve name '{subject}'.\",\"subject\":\"{subject}\",\"primary\":{{\"file\":\"{file}\",\"startByte\":{start},\"endByte\":{end}}},\"related\":[],\"fixes\":[]}}"
            );
            1
        }
    }
}

#[cfg(feature = "native-session-v1")]
mod native_session;

mod machine_v1;
// Vendored byte for byte, so it keeps its own formatting.
#[rustfmt::skip]
mod select_arms_v1;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--machine-v1") {
        std::process::exit(
            if machine_v1::run(&args) == std::process::ExitCode::SUCCESS {
                0
            } else {
                1
            },
        );
    }

    #[cfg(feature = "native-session-v1")]
    if args.first().is_some_and(|a| a == "--native-session-v1") {
        if let Err(error) = native_session::run(&args[1..]) {
            eprintln!("orescranelift: {error}");
            std::process::exit(1);
        }
        return;
    }
    if args
        .first()
        .is_some_and(|a| a == "--diagnostic-format=jsonl")
    {
        std::process::exit(portable_jsonl(&args));
    }
    // The launcher requests a check-only operation with the default runtime
    // policy. Reuse the existing bounded portable checker, not JIT execution.
    if args
        .first()
        .is_some_and(|a| a == "--permission-check=runtime")
    {
        if args.len() != 3 || args[1] != "--check" || args[2].to_string_lossy().starts_with('-') {
            eprintln!("E_ARGS: check transport requires exactly one .atto source");
            std::process::exit(2);
        }
        let mut portable_args = args;
        portable_args[0] = "--diagnostic-format=jsonl".into();
        std::process::exit(portable_jsonl(&portable_args));
    }
    if let Err(e) = run() {
        eprintln!("orescranelift: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod incremental_object_tests {
    use super::*;
    #[test]
    fn observed_object_validation_rollback() {
        let a = "pub fnc main(): int { return 41+1; }";
        let b = "pub fnc main(): int { return 41+2; }";
        let (mut session, reader) = IncrementalObjectSession::observed();
        let zero = ObjectObservationMetadata {
            generation: 0,
            compiled: 0,
            reused: 0,
            retained: 0,
            partitions: 0,
        };
        assert_eq!(reader.read(0), Some(zero));
        assert!(reader.read(2).is_none());
        let (first, hit) = session
            .build_checked(a, false, |bytes| {
                assert!(!bytes.is_empty());
                let other = reader.clone();
                std::thread::spawn(move || assert_eq!(other.read(1), Some(zero)))
                    .join()
                    .unwrap();
                Ok(())
            })
            .unwrap();
        assert!(!hit);
        let committed = ObjectObservationMetadata {
            generation: 1,
            compiled: 1,
            reused: 0,
            retained: 1,
            partitions: 1,
        };
        assert_eq!(reader.read(0), Some(committed));
        assert_eq!(
            session
                .build_checked(b, false, |bytes| {
                    assert_ne!(bytes, first.as_slice());
                    assert_eq!(reader.read(1), Some(committed));
                    Err("validation refused".into())
                })
                .unwrap_err(),
            "validation refused"
        );
        assert!(session.build("invalid source", false).is_err());
        assert_eq!(reader.read(0), Some(committed));
        assert_eq!(
            session
                .build_checked(a, false, |_| Err("warm refused".into()))
                .unwrap_err(),
            "warm refused"
        );
        assert_eq!(reader.read(0), Some(committed));
        assert_eq!(session.build(a, false).unwrap(), (first, true));
        assert_eq!(
            reader.read(0),
            Some(ObjectObservationMetadata {
                generation: 2,
                compiled: 0,
                reused: 1,
                retained: 1,
                partitions: 1
            })
        );
        let (edit, hit) = session.build(b, false).unwrap();
        assert!(!hit);
        assert_eq!(
            edit,
            backend::emit_object(&frontend::parse(b).unwrap()).unwrap()
        );
        let last = ObjectObservationMetadata {
            generation: 3,
            compiled: 1,
            reused: 0,
            retained: 1,
            partitions: 1,
        };
        drop(session);
        assert_eq!(reader.read(1), Some(last));
        println!("CRANELIFT_OBSERVATION_PASS");
    }
    #[test]
    fn exact_native_object_reuse() {
        let a = "pub fnc main(): int { return 41+1; }";
        let b = "pub fnc main(): int { return 41+2; }";
        let mut s = IncrementalObjectSession::default();
        let (cold, hit) = s.build(a, true).unwrap();
        assert!(!hit);
        assert_eq!(
            cold,
            backend::emit_object(&frontend::parse(a).unwrap()).unwrap()
        );
        let (warm, hit) = s.build(a, false).unwrap();
        assert!(hit);
        assert_eq!(warm, cold);
        let (edit, hit) = s.build(b, false).unwrap();
        assert!(!hit);
        assert_eq!(
            edit,
            backend::emit_object(&frontend::parse(b).unwrap()).unwrap()
        );
        assert_ne!(cold, edit);
        let bad = "pub fnc main(): int { return missing; }";
        assert_eq!(
            s.build(bad, false).unwrap_err(),
            frontend::parse(bad).unwrap_err()
        );
        assert_eq!(s.build(b, false).unwrap(), (edit.clone(), true));
        let dir =
            std::env::temp_dir().join(format!("atto-clif-incremental-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let host = dir.join("host.c");
        std::fs::write(&host,"#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-1;int32_t rc=oreslang_scalar_entry(0,0,0,0,&out);return rc==0?(int)out:255;}\n").unwrap();
        for (bytes, expected) in [(cold, 42), (warm, 42), (edit, 43)] {
            let obj = dir.join("guest.o");
            let exe = dir.join("guest");
            std::fs::write(&obj, bytes).unwrap();
            assert!(
                std::process::Command::new("cc")
                    .arg(&host)
                    .arg(&obj)
                    .arg("-o")
                    .arg(&exe)
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                std::process::Command::new(&exe).status().unwrap().code(),
                Some(expected)
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
        println!("INCREMENTAL_CRANELIFT|actual-aot-guest=42/43|rollback");
    }
}
