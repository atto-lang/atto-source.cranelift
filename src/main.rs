#[cfg(not(target_arch = "wasm32"))]
pub mod left_right_metadata;
// Host-only STOP ledger; no guest supervisor lowering.
#[allow(dead_code)]
mod actor_isolation_access_v1;
mod backend;
mod callable_metadata_plan_v1;
mod closed_metadata_scalar_v1;
mod counted_static_ready;
pub mod critical_gate;
mod frontend;
mod guarded_i32;
#[path = "frontend/sequence_native.rs"]
mod sequence_frontend;
mod sequence_native;
// Internal analysis only; no guest parking lowering.
mod functional_pipelines;
mod index_declarations_v1;
mod index_scalar_cfg;
pub mod layout;
mod linked_native;
mod module_link;
mod namespace_provider;
#[allow(dead_code)]
mod owned_region;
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
use orescranelift::isolate;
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

// Dispatch to the package-authorized linker only for a real import header.
// A line inside a multiline comment is not an import, and its text must not
// cause the otherwise valid single-unit scalar compiler to require a package
// manifest. This is a routing check, NOT an alternate import parser: the
// restricted module linker still validates every admitted header and forbids
// unsupported block-comment syntax within imported source graphs.
fn has_real_import_header(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut pos = 0;
    let mut block_depth = 0usize;
    let mut line_comment = false;
    let mut quote = false;
    let mut escaped = false;
    let mut at_line_start = true;
    while pos < bytes.len() {
        let current = bytes[pos];
        if current == b'\n' {
            line_comment = false;
            at_line_start = true;
            pos += 1;
            continue;
        }
        if line_comment {
            pos += 1;
            continue;
        }
        if block_depth > 0 {
            if bytes[pos..].starts_with(b"/*") {
                block_depth += 1;
                pos += 2;
            } else if bytes[pos..].starts_with(b"*/") {
                block_depth -= 1;
                pos += 2;
            } else {
                pos += 1;
            }
            continue;
        }
        if quote {
            if escaped {
                escaped = false;
            } else if current == b'\\' {
                escaped = true;
            } else if current == b'"' {
                quote = false;
            }
            pos += 1;
            continue;
        }
        if bytes[pos..].starts_with(b"//") {
            line_comment = true;
            pos += 2;
            continue;
        }
        if bytes[pos..].starts_with(b"/*") {
            block_depth = 1;
            pos += 2;
            continue;
        }
        if at_line_start && matches!(current, b' ' | b'\t' | b'\r') {
            pos += 1;
            continue;
        }
        if at_line_start && bytes[pos..].starts_with(b"import ") {
            return true;
        }
        at_line_start = false;
        if current == b'"' {
            quote = true;
        }
        pos += 1;
    }
    false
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

fn run() -> Result<(), String> {
    let mut argv = std::env::args_os();
    let _ = argv.next();
    let mode = argv.next().ok_or(
        "usage: orescranelift run|run-traced|ir|isolate|check|emit-object|emit-object-i32|emit-object-static-i32|emit-object-static-i32-scale|emit-object-u64|emit-object-strict|emit-attached-struct-object|emit-contextual-object|emit-durable-counter-object|emit-durable-scalar-object|emit-counted-static-ready-object|emit-sequence-object|emit-sequence-heap32-object-v1|emit-growing-array-object-v1 <file.atto|file.ores> [i64 args...] or hotload-capabilities",
    )?.into_string().map_err(|_| "invalid command mode encoding")?;
    if mode == "--venv-compiler-facts-v1" {
        if argv.next().is_some() {
            return Err("--venv-compiler-facts-v1 must be used alone".into());
        }
        let mut out = std::io::stdout().lock();
        writeln!(out, "atto-compiler-facts-v1\nbackend=cranelift\nversion={}\ncompiler_host_arch={}\ncompiler_host_os={}\noutput_family=scalar-jit-and-object-subset\nsource_commit=unverified\nartifact_sha256=unverified\nruntime_abi=unverified\nmemory_abi=unverified\nmemory_enforcement=unverified\nguest_aot=unverified\nguest_zero_gc=unverified\ncompiler_execution=not-authorized",
            env!("CARGO_PKG_VERSION"), std::env::consts::ARCH, std::env::consts::OS).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        return Ok(());
    }
    // Host-only declaration facts use the same bounded file admission as the
    // ordinary compiler, without creating executable code.
    if mode == "--index-facts-v1" || mode == "--index-call-graph-v1" || mode == "--index-cfg-v1" {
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
        return Err("usage: orescranelift run|run-traced|ir|isolate|check|emit-object|emit-object-i32|emit-object-static-i32|emit-object-static-i32-scale|emit-object-u64|emit-object-strict|emit-attached-struct-object|emit-contextual-object|emit-durable-counter-object|emit-durable-scalar-object|emit-counted-static-ready-object|emit-sequence-object|emit-sequence-heap32-object-v1|emit-growing-array-host-backed-v1|emit-growing-array-object-v1 <file.atto|file.ores> [i64 args...] or hotload-capabilities".into());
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
        let object=sequence_native::emit_growing(source)?;
        return std::io::stdout().lock().write_all(&object).map_err(|e|e.to_string());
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
    let linked_source = has_real_import_header(source);
    if linked_source {
        // Module graphs must not enter the experimental host-mediated
        // TenantVM isolate lane, even before reading imported source files.
        if mode == "isolate" {
            return Err("E_LINK_ISOLATE_UNSUPPORTED".into());
        }
        let functions = module_link::parse(&path, source)?;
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
    // Retain bounded scalar admission diagnostics only if all existing
    // fallback lanes reject. This is diagnostic-only: never grant admission,
    // suppress successful fallback, or raise a parser resource limit.
    let mut standalone_budget_error = None;
    if generic_program.is_none()
        && path.extension().and_then(|ext| ext.to_str()) == Some("atto")
        && let Ok((functions, source_tuple_or_named)) =
            functional_pipelines::parse_cli_linked_native(source).inspect_err(|reason| {
                if matches!(
                    reason.as_str(),
                    "E_PIPE_SOURCE_LIMIT" | "E_PIPE_TOKEN_LIMIT" | "E_PIPE_FUNCTION_LIMIT"
                ) {
                    standalone_budget_error = Some(reason.clone());
                }
            })
        && ((source_tuple_or_named && functional_pipelines::requires_tuple_lowering(&functions))
            || (!source.contains("|>")
                && !source.contains("<|")
                && !source.contains(": int ->")
                && (functions.len() > 1
                    || functional_pipelines::requires_named_boolean_lowering(&functions)
                    // Keep the ordinary standalone scalar ABI and depth contract.
                    // The alternate typed lane is needed only for forms outside
                    // that grammar, not for a standalone depth-budget denial.
                    || (functions.first().is_some_and(|f| f.params.is_empty())
                        && functional_pipelines::requires_named_integer_intrinsic_lowering(
                            &functions,
                        )
                        && frontend::parse(source)
                            .is_err_and(|error| error != "expression depth budget exceeded"))
                    || functional_pipelines::requires_closed_conditional_lowering(&functions))))
    {
        // Closed standalone graphs may use the same fully validated object
        // emitter as conditional-return graphs. Imported graphs remain separate.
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
            Err(original)
                if source.contains("|>")
                    || source.contains("<|")
                    || source.contains(": int ->") =>
            {
                // The independent pure parser must share the outer admission gates.
                frontend::validate_source_envelope(source)?;
                functional_pipelines::parse(source)
                    .map_err(|reason| format!("{reason} (stage-0: {original})"))?
            }
            Err(original) => {
                return Err(match standalone_budget_error {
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

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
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
