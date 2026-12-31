//! Bounded, explicitly-authorized source graph for the trusted scalar JIT.
//! Declared path dependencies are admitted for the linked scalar profile.
//! No fallback to ambient ORES_PATHS, user directories, or arbitrary imports.
use crate::frontend::{line_break_width, quoted_source::scan_quoted, skip_block_comment};
use crate::functional_pipelines;
use crate::functional_pipelines::{Fn as ScalarFn, LinkedImportKind, LinkedUnit};
use crate::open_source_file;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_IMPORTS: usize = 8;
const MAX_MODULE_BYTES: u64 = 16 * 1024;
const MAX_NOMINAL_MODULE_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_GRAPH_EDGES: usize = 32;
const MAX_EXPANDED_SOURCE_GRAPH_EDGES:usize=512;
const MAX_SOURCE_GRAPH_DEPTH: usize = 16;
const MAX_MANIFEST_BYTES: u64 = 4096;
const MAX_SPECIFIER_BYTES: usize = 256;
const MAX_PACKAGES: usize = 128;
const MAX_PACKAGE_DEPTH: usize = 32;

struct NamedImport {
    kind: LinkedImportKind,
    exported_name: String,
    local_name: String,
    specifier: String,
    package: bool,
    library_source: Option<&'static str>,
}

/// Exact compiler-owned policy sources from the shared stdlib lock. The two
/// historical layer aliases resolve to the same embedded pure core source.
fn library_source(specifier: &str) -> Option<&'static str> {
    let selector = specifier.strip_prefix("atto.").unwrap_or(specifier);
    let selector = selector.strip_suffix(".atto").unwrap_or(selector);
    match selector {
        "core/budget_growth_v2" | "alloc/budget_growth_v2" =>
            Some(include_str!("../stdlib/core/budget_growth_v2.atto")),
        "core/html_text_width_v1" | "std/html_text_width_v1" =>
            Some(include_str!("../stdlib/core/html_text_width_v1.atto")),
        "core/utf8_width_v1" => Some(include_str!("../stdlib/core/utf8_width_v1.atto")),
        // These compiler-owned namespace interfaces carry only a trusted
        // typed provider binding. Their operations require native admission.
        "std/fs" => Some("define pub module fs as end"),
        "std/http" => Some("define pub module http as end"),
        "std/stream"=>Some("define pub module stream as end"),
        "std/rx"=>Some("define pub module rx as end"),
        "std/flow"=>Some("define pub module flow as end"),
        "std/db/sqlite" => Some("define pub module sqlite as end"),
        "std/json_text_object" => Some(include_str!("../stdlib/std/json_text_object.atto")),
        "alloc/string" => Some(include_str!("../stdlib/alloc/string.atto")),
        _ => None,
    }
}

fn valid_identifier(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn parse_import_line(line: &str) -> Result<NamedImport, String> {
    let line = line.trim();
    let remainder = line.strip_prefix("import ").ok_or("E_LINK_IMPORT_SYNTAX")?;
    let namespace_prefix = remainder.strip_prefix("namespace ").or_else(||remainder.strip_prefix("ns "));
    let builtin_selector = remainder.split_once(" from ").map(|(_,path)|path.trim_end_matches(';').trim_matches(['\'', '"'])).is_some_and(|path|["core.","alloc.","std."].iter().any(|prefix|path.starts_with(prefix)));
    let namespace = namespace_prefix.is_some() || (builtin_selector && !remainder.starts_with("module ") && !remainder.starts_with("fnc "));
    let remainder = namespace_prefix.unwrap_or(remainder);
    let (kind, remainder) = match remainder.strip_prefix("module ") {
        Some(selector) => (LinkedImportKind::Module, selector),
        None if namespace => (LinkedImportKind::Module, remainder),
        None => (
            LinkedImportKind::Function,
            remainder.strip_prefix("fnc ").unwrap_or(remainder),
        ),
    };
    let (name, path) = remainder
        .split_once(" from ")
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    let (exported_name, local_name) = name.split_once(" as ").unwrap_or((name, name));
    if !valid_identifier(exported_name) || !valid_identifier(local_name) {
        return Err("E_LINK_IMPORT_NAME".into());
    }
    if functional_pipelines::reserved_sum_name(exported_name)
        || functional_pipelines::reserved_sum_name(local_name)
    {
        return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
    }
    let (package, path) = match path.strip_prefix("pkg ") {
        Some(selector) => (true, selector),
        None => (false, path),
    };
    if namespace && package {
        return Err("E_LINK_PACKAGE_SELECTOR_UNSUPPORTED".into());
    }
    if package && kind != LinkedImportKind::Module {
        return Err("E_LINK_PACKAGE_SELECTOR_UNSUPPORTED".into());
    }
    let literal = path.strip_suffix(';').ok_or("E_LINK_IMPORT_SYNTAX")?.trim();
    let raw = literal
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .or_else(|| {
            if package || namespace {
                literal
                    .strip_prefix('\'')
                    .and_then(|p| p.strip_suffix('\''))
            } else {
                None
            }
        })
        .or_else(|| namespace.then_some(literal))
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    let canonical;
    let raw = if namespace {
        let (layer, unit) = raw.split_once('.').ok_or("E_LIBRARY_PROFILE_UNSUPPORTED")?;
        if !matches!(layer, "core" | "alloc" | "std") || !unit.split('.').all(valid_identifier) {
            return Err("E_LIBRARY_PROFILE_UNSUPPORTED: namespace must match its compiler-owned library unit".into());
        }
        let unit_name=unit.rsplit('.').next().ok_or("E_LIBRARY_PROFILE_UNSUPPORTED")?;
        if unit_name!=exported_name{return Err("E_LIBRARY_PROFILE_UNSUPPORTED: namespace selector does not match its compiler-owned unit".into());}
        canonical = format!("atto.{layer}/{}", unit.replace('.', "/"));
        &canonical
    } else {
        raw
    };
    if raw.contains(['"', '\'']) || raw.len() > MAX_SPECIFIER_BYTES {
        return Err("E_LINK_PATH_SYNTAX".into());
    }
    let library_source = if !package && kind == LinkedImportKind::Module {
        library_source(raw)
    } else {
        None
    };
    if !package && library_source.is_none() &&
        ["core", "alloc", "std", "atto", "ores"].iter().any(|root| {
            raw == *root
                || raw
                    .strip_prefix(root)
                    .is_some_and(|suffix| suffix.starts_with('.') || suffix.starts_with('/'))
        }) {
        return Err("E_LIBRARY_PROFILE_UNSUPPORTED: compiler-owned modules require verified profile lowering".into());
    }
    Ok(NamedImport {
        kind,
        exported_name: exported_name.to_owned(),
        local_name: local_name.to_owned(),
        specifier: raw.to_owned(),
        package,
        library_source,
    })
}

// Use the same bounded comment and quoted-literal cursors as the frontend.
// Mask block comments before splitting directive lines, preserving offsets
// and preventing import-looking text inside comments from reaching the linker.
pub(crate) struct ImportHeader<'a> {
    source: Cow<'a, str>,
    offsets: Vec<usize>,
}

pub(crate) fn source_with_import_header(source: &str) -> Result<Option<ImportHeader<'_>>, String> {
    if !source.contains("import ") {
        return Ok(None);
    }
    let bytes = source.as_bytes();
    let mut masked = None;
    let mut offsets = Vec::new();
    let mut at_line_start = true;
    let mut at = 0;
    while at < bytes.len() {
        let newline = line_break_width(bytes, at);
        if newline != 0 {
            at_line_start = true;
            at += newline;
        } else if bytes[at..].starts_with(b"//") {
            at += 2;
            while at < bytes.len() && line_break_width(bytes, at) == 0 {
                at += 1;
            }
        } else if bytes[at..].starts_with(b"/*") {
            let end = skip_block_comment(bytes, at)?;
            let output = masked.get_or_insert_with(|| bytes.to_vec());
            while at < end {
                let newline = line_break_width(bytes, at);
                if newline == 0 {
                    output[at] = b' ';
                    at += 1;
                } else {
                    at_line_start = true;
                    at += newline;
                }
            }
        } else if bytes[at..].starts_with(b"*/") {
            return Err(format!("unexpected block comment terminator at byte {at}"));
        } else if matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        } else {
            if at_line_start && bytes[at..].starts_with(b"import ") {
                if offsets.len() == MAX_IMPORTS {
                    return Err("E_LINK_IMPORT_LIMIT".into());
                }
                offsets.push(at);
            }
            at_line_start = false;
            at = if matches!(bytes[at], b'\'' | b'"' | b'`') {
                scan_quoted(source, at)?
            } else {
                at + 1
            };
        }
    }
    if offsets.is_empty() {
        return Ok(None);
    }
    let source = match masked {
        Some(output) => Cow::Owned(String::from_utf8(output).map_err(|_| "E_LINK_INVALID_UTF8")?),
        None => Cow::Borrowed(source),
    };
    Ok(Some(ImportHeader { source, offsets }))
}

fn split_entry(header: ImportHeader<'_>) -> Result<(String, Vec<NamedImport>), String> {
    let source = header.source.as_ref();
    let bytes = source.as_bytes();
    let mut offsets = header.offsets.into_iter().peekable();
    let mut stripped = String::with_capacity(source.len());
    let mut imports = Vec::new();
    let mut declarations_started = false;
    let mut namespace_seen = false;
    let mut unique = HashSet::new();
    let mut start = 0;
    while start < source.len() {
        let mut end = start;
        while end < source.len() && line_break_width(bytes, end) == 0 {
            end += 1;
        }
        let next = end + line_break_width(bytes, end);
        if let Some(offset) = offsets.next_if(|offset| *offset < end) {
            if declarations_started {
                return Err("E_LINK_IMPORT_ORDER".into());
            }
            let item = parse_import_line(&source[offset..end])?;
            if !unique.insert(item.local_name.clone()) {
                return Err("E_LINK_DUP_BINDING".into());
            }
            imports.push(item);
            // Preserve the line boundary so a removed import cannot merge tokens.
            stripped.push_str(&source[end..next]);
        } else {
            let line = &source[start..next];
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("//") {
                if !declarations_started
                    && !namespace_seen
                    && imports.is_empty()
                    && namespace_header(trimmed)
                {
                    namespace_seen = true;
                } else {
                    declarations_started = true;
                }
            }
            stripped.push_str(line);
        }
        start = next;
    }
    Ok((stripped, imports))
}

// A file may declare its namespace before the static import header. Leave
// the namespace tokens intact for the declaration and export checkers.
fn namespace_header(line: &str) -> bool {
    let code = line.split_once("//").map_or(line, |(code, _)| code).trim();
    code.strip_prefix("namespace ")
        .or_else(|| code.strip_prefix("use namespace "))
        .and_then(|name| name.strip_suffix(';'))
        .is_some_and(|name| name.trim().split('.').all(valid_identifier))
}

fn checked_relative_path(text: &str) -> Result<&str, String> {
    if text.len() > MAX_SPECIFIER_BYTES
        || text.is_empty()
        || text.contains('\\')
        || text.contains(':')
        || text.chars().any(char::is_control)
    {
        return Err("E_LINK_PATH_SYNTAX".into());
    }
    for segment in text.split('/') {
        if segment.is_empty()
            || matches!(segment, "." | "..")
            || segment.starts_with('.')
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err("E_LINK_PATH_TRAVERSAL".into());
        }
    }
    Ok(text)
}

fn checked_path_suffix(text: &str) -> Result<&str, String> {
    if !text.ends_with(".atto") {
        return Err("E_LINK_PATH_SYNTAX".into());
    }
    checked_relative_path(text)
}

fn load_bounded(path: &Path, max: u64) -> Result<String, String> {
    // Reuse the CLI's descriptor-relative openat/O_NOFOLLOW policy on Unix.
    let source = open_source_file(path).map_err(|reason| format!("E_LINK_SOURCE_OPEN {reason}"))?;
    let mut bytes = Vec::new();
    source
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("E_LINK_SOURCE_READ {e}"))?;
    if bytes.len() as u64 > max {
        return Err("E_LINK_SOURCE_BUDGET".into());
    }
    String::from_utf8(bytes).map_err(|_| "E_LINK_INVALID_UTF8".into())
}

fn manifest_has_package_name(source: &str) -> bool {
    // Only the minimal explicitly supported package marker format is
    // admissible. Unknown TOML keys/sections must not silently grant roots.
    let mut in_package = false;
    let mut saw_package = false;
    let mut saw_schema = false;
    let mut saw_name = false;
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[package]" && !saw_package && saw_schema {
            saw_package = true;
            in_package = true;
            continue;
        }
        if !in_package {
            if line == r#"schema_version = "1""# && !saw_schema {
                saw_schema = true;
                continue;
            }
            return false;
        }
        if saw_name {
            return false;
        }
        let Some(value) = line.strip_prefix("name") else {
            return false;
        };
        let Some(value) = value.trim_start().strip_prefix('=') else {
            return false;
        };
        let value = value.trim();
        let Some(inner) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
            return false;
        };
        if inner.is_empty()
            || !inner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return false;
        }
        saw_name = true;
    }
    saw_schema && saw_package && saw_name
}

fn absolute_entry(path: &Path) -> Result<PathBuf, String> {
    // Do not normalize a lexical .. that the CLI's no-follow policy rejected.
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
    {
        return Err("E_LINK_ENTRY_TRAVERSAL".into());
    }
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        let cwd = std::env::current_dir().map_err(|e| format!("E_LINK_CWD {e}"))?;
        Ok(cwd.join(path))
    }
}

struct PackageRoot {
    directory: PathBuf,
    source_roots: Vec<PathBuf>,
    canonical: bool,
    name: String,
    dependencies: HashMap<String, String>,
    namespaces: HashMap<String, String>,
    exports: HashMap<String, String>,
}

impl PackageRoot {
    fn admit_source(&self, path: &Path) -> Result<(), String> {
        if !path.starts_with(&self.directory) {
            return Err("E_LINK_OUTSIDE_PACKAGE".into());
        }
        if !self.source_roots.iter().any(|root| path.starts_with(root)) {
            return Err("E_LINK_OUTSIDE_SOURCE_ROOTS".into());
        }
        Ok(())
    }
}

fn parse_canonical_manifest(source: &str, directory: &Path) -> Result<PackageRoot, String> {
    const INVALID: &str = "E_LINK_INVALID_MANIFEST";
    let document = source.parse::<toml::Table>().map_err(|_| INVALID)?;
    if document.keys().any(|key| {
        !matches!(
            key.as_str(),
            "schema_version"
                | "package"
                | "project"
                | "source"
                | "entrypoints"
                | "dependencies"
                | "namespaces"
                | "exports"
        )
    }) {
        return Err("E_LINK_MANIFEST_PROFILE_UNSUPPORTED".into());
    }
    let read_table = |name| {
        document
            .get(name)
            .map(|value| value.as_table().ok_or(INVALID))
            .transpose()
    };
    let package = read_table("package")?;
    let project = read_table("project")?;
    match document.get("schema_version") {
        Some(version) if version.as_str() == Some("1") => {}
        None if package.is_some() => {}
        _ => return Err(INVALID.into()),
    }
    let identity = package.or(project).ok_or(INVALID)?;
    let name = identity
        .get("name")
        .and_then(toml::Value::as_str)
        .ok_or(INVALID)?;
    let valid_local_name = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if !(valid_local_name || package.is_some() && valid_scoped_name(name)) {
        return Err(INVALID.into());
    }
    if valid_scoped_name(name)
        && !identity
            .get("version")
            .and_then(toml::Value::as_str)
            .is_some_and(valid_version)
    {
        return Err("E_PACKAGE_MANIFEST: expected exact package version".into());
    }
    if let Some(package) = package {
        require_manifest_identity(package, false)?;
    }
    if let Some(project) = project {
        require_manifest_identity(project, true)?;
    }
    if let Some(entrypoints) = read_table("entrypoints")? {
        for value in entrypoints.values() {
            checked_path_suffix(value.as_str().ok_or(INVALID)?)?;
        }
    }
    let mut source_roots = Vec::new();
    if let Some(source) = read_table("source")? {
        if source
            .keys()
            .any(|key| !matches!(key.as_str(), "roots" | "import_paths"))
            || source
                .get("import_paths")
                .is_some_and(|paths| !matches!(paths.as_array(), Some(paths) if paths.is_empty()))
        {
            return Err("E_LINK_MANIFEST_PROFILE_UNSUPPORTED".into());
        }
        if let Some(roots) = source.get("roots") {
            for root in roots.as_array().ok_or(INVALID)? {
                let root = root.as_str().ok_or(INVALID)?;
                source_roots.push(if root == "." {
                    directory.to_path_buf()
                } else {
                    directory.join(checked_relative_path(root)?)
                });
            }
        }
    }
    if source_roots.is_empty() {
        source_roots.push(directory.to_path_buf());
    }
    let mut dependencies = HashMap::new();
    if let Some(table) = read_table("dependencies")? {
        if !valid_scoped_name(name) {
            return Err(
                "E_PACKAGE_MANIFEST: declared dependencies require a scoped package".into(),
            );
        }
        for (dependency, value) in table {
            if !valid_scoped_name(dependency) {
                return Err("E_PACKAGE_MANIFEST: invalid dependency name".into());
            }
            let path_table = value
                .as_table()
                .ok_or("E_LINK_PACKAGE_VERSION_UNSUPPORTED")?;
            let path = path_table
                .get("path")
                .and_then(toml::Value::as_str)
                .filter(|_| path_table.len() == 1)
                .ok_or("E_LINK_PACKAGE_VERSION_UNSUPPORTED")?;
            dependency_directory(directory, path)?;
            dependencies.insert(dependency.clone(), path.to_owned());
        }
    }
    let mut namespaces = HashMap::new();
    if let Some(table) = read_table("namespaces")? {
        for (namespace, value) in table {
            if !namespace.split('.').all(valid_identifier) {
                return Err("E_PACKAGE_NAMESPACE: invalid namespace name".into());
            }
            let path = value.as_str().ok_or(INVALID)?;
            let path = if path.ends_with('/') {
                format!("{path}namespace.atto")
            } else {
                path.to_owned()
            };
            checked_path_suffix(&path)?;
            if namespaces.values().any(|existing| existing == &path) {
                return Err("E_PACKAGE_NAMESPACE: duplicate namespace entry file".into());
            }
            namespaces.insert(namespace.clone(), path);
        }
    }
    let mut exports = HashMap::new();
    if let Some(table) = read_table("exports")? {
        for (subpath, value) in table {
            checked_relative_path(subpath)?;
            let namespace = value.as_str().ok_or(INVALID)?;
            if namespace == "default" || !namespaces.contains_key(namespace) {
                return Err("E_PACKAGE_NAMESPACE: unknown exported namespace".into());
            }
            exports.insert(subpath.clone(), namespace.to_owned());
        }
    }
    Ok(PackageRoot {
        directory: directory.to_path_buf(),
        source_roots,
        canonical: true,
        name: name.to_owned(),
        dependencies,
        namespaces,
        exports,
    })
}

fn require_manifest_identity(table: &toml::Table, project: bool) -> Result<(), String> {
    for (key, value) in table {
        match key.as_str() {
            "name" | "version" if value.as_str().is_some_and(|text| !text.is_empty()) => {}
            "root" if project && value.as_str() == Some(".") => {}
            _ => return Err("E_LINK_MANIFEST_PROFILE_UNSUPPORTED".into()),
        }
    }
    Ok(())
}

fn package_root(entry: &Path) -> Result<PackageRoot, String> {
    let mut directory = entry
        .parent()
        .ok_or("E_LINK_ENTRY_DIRECTORY")?
        .to_path_buf();
    loop {
        let canonical = directory.join(".atto.pkg.toml");
        match std::fs::symlink_metadata(&canonical) {
            Ok(_) => {
                let contents = load_bounded(&canonical, MAX_MANIFEST_BYTES)?;
                return parse_canonical_manifest(&contents, &directory);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("E_LINK_MANIFEST_LOOKUP {e}")),
        }
        let marker = directory.join(".ores.pkg.toml");
        match std::fs::symlink_metadata(&marker) {
            Ok(_) => {
                let contents = load_bounded(&marker, MAX_MANIFEST_BYTES)?;
                if !manifest_has_package_name(&contents) {
                    return Err("E_LINK_INVALID_MANIFEST".into());
                }
                return Ok(PackageRoot {
                    source_roots: vec![directory.clone()],
                    directory,
                    canonical: false,
                    name: String::new(),
                    dependencies: HashMap::new(),
                    namespaces: HashMap::new(),
                    exports: HashMap::new(),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("E_LINK_MANIFEST_LOOKUP {e}")),
        }
        // A nearer legacy package marker must block inheritance from a
        // parent modern root. If both exist here, the modern marker above
        // is authoritative and wins before this legacy check.
        let legacy = directory.join(".oreslangc.cfg.toml");
        match std::fs::symlink_metadata(&legacy) {
            Ok(_) => return Err("E_LINK_LEGACY_PACKAGE_BOUNDARY".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("E_LINK_MANIFEST_LOOKUP {e}")),
        }
        if !directory.pop() {
            return Err("E_LINK_PACKAGE_ROOT_REQUIRED".into());
        }
    }
}

fn require_no_nested_manifest(root: &Path, target: &Path) -> Result<(), String> {
    let relative = target
        .strip_prefix(root)
        .map_err(|_| "E_LINK_OUTSIDE_PACKAGE")?;
    let mut cursor = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(segment) = components.next() {
        if components.peek().is_none() {
            break; // Last component is the imported source file itself.
        }
        cursor.push(segment);
        for marker in [".atto.pkg.toml", ".ores.pkg.toml", ".oreslangc.cfg.toml"] {
            match std::fs::symlink_metadata(cursor.join(marker)) {
                Ok(_) => return Err("E_LINK_NESTED_PACKAGE".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("E_LINK_PACKAGE_BOUNDARY {e}")),
            }
        }
    }
    Ok(())
}

fn resolve_import(entry: &Path, root: &PackageRoot, spec: &str) -> Result<PathBuf, String> {
    let (base, remainder) = if let Some(path) = spec.strip_prefix('+') {
        if path.starts_with('/') && !root.canonical {
            return Err("E_LINK_RETIRED_ROOT_PREFIX".into());
        }
        (
            root.directory.as_path(),
            path.strip_prefix('/').unwrap_or(path),
        )
    } else if let Some(path) = spec.strip_prefix("./") {
        (entry.parent().ok_or("E_LINK_ENTRY_DIRECTORY")?, path)
    } else if root.canonical && spec.starts_with("../") {
        let mut base = entry.parent().ok_or("E_LINK_ENTRY_DIRECTORY")?;
        let mut remainder = spec;
        while let Some(path) = remainder.strip_prefix("../") {
            if base == root.directory {
                return Err("E_LINK_OUTSIDE_PACKAGE".into());
            }
            base = base.parent().ok_or("E_LINK_OUTSIDE_PACKAGE")?;
            remainder = path;
        }
        (base, remainder)
    } else {
        return Err("E_LINK_UNSUPPORTED_IMPORT_KIND".into());
    };
    let unqualified = checked_relative_path(remainder)?;
    let with_ext;
    let suffix = if root.canonical && Path::new(unqualified).extension().is_none() {
        with_ext = format!("{unqualified}.atto");
        with_ext.as_str()
    } else {
        checked_path_suffix(unqualified)?
    };
    let candidate = base.join(suffix);
    root.admit_source(&candidate)?;
    require_no_nested_manifest(&root.directory, &candidate)?;
    Ok(candidate)
}

fn valid_scoped_name(name: &str) -> bool {
    name.strip_prefix('@').is_some_and(|name| {
        let mut count = 0;
        for part in name.split('.') {
            count += 1;
            let bytes = part.as_bytes();
            if bytes.is_empty()
                || bytes.len() > 64
                || !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                || !bytes.iter().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_')
                })
            {
                return false;
            }
        }
        count == 3
    })
}

fn valid_version(version: &str) -> bool {
    let parts = version.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 9
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
}

fn dependency_directory(directory: &Path, path: &str) -> Result<PathBuf, String> {
    // Path dependency declarations may name a sibling using leading ../.
    // Never normalize an interior component followed by ..: that could hide
    // a symlink. The existing descriptor-relative no-follow reader checks
    // every component of the resulting absolute manifest/source path.
    let mut base = directory.to_path_buf();
    let mut tail = path.strip_prefix("./").unwrap_or(path);
    while let Some(next) = tail.strip_prefix("../") {
        if !base.pop() {
            return Err("E_PACKAGE_PATH: parent traversal escapes filesystem root".into());
        }
        tail = next;
    }
    let suffix = checked_relative_path(tail)?;
    Ok(base.join(suffix))
}

fn collect_path_dependencies(
    owner: &PackageRoot,
    packages: &mut HashMap<String, PackageRoot>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_PACKAGE_DEPTH || !visiting.insert(owner.name.clone()) {
        return Err("E_PACKAGE_CYCLE: cyclic or over-deep dependency graph".into());
    }
    for (name, path) in &owner.dependencies {
        if visiting.contains(name) {
            return Err("E_PACKAGE_CYCLE: path dependency cycle".into());
        }
        let directory = dependency_directory(&owner.directory, path)?;
        if let Some(known) = packages.get(name) {
            if known.directory != directory {
                return Err("E_PACKAGE_DUPLICATE: package name resolves to multiple roots".into());
            }
            continue;
        }
        if packages.len() + visiting.len() >= MAX_PACKAGES {
            return Err("E_PACKAGE_LIMIT: dependency graph is too large".into());
        }
        let manifest_path = directory.join(".atto.pkg.toml");
        let text = load_bounded(&manifest_path, MAX_MANIFEST_BYTES)?;
        let dependency = parse_canonical_manifest(&text, &directory)?;
        if dependency.name != *name {
            return Err(
                "E_PACKAGE_NAME: declared dependency identity does not match manifest".into(),
            );
        }
        collect_path_dependencies(&dependency, packages, visiting, depth + 1)?;
        packages.insert(name.clone(), dependency);
    }
    visiting.remove(&owner.name);
    Ok(())
}

fn resolve_package_export(
    importer: &PackageRoot,
    packages: &HashMap<String, PackageRoot>,
    selector: &str,
) -> Result<(PathBuf, String), String> {
    let (name, subpath) = selector
        .split_once('/')
        .ok_or("E_PACKAGE_NAMESPACE: module selector requires an exported subpath")?;
    if !valid_scoped_name(name) || !importer.dependencies.contains_key(name) {
        return Err("E_PACKAGE_UNDECLARED: package dependency must be declared".into());
    }
    checked_relative_path(subpath)?;
    let package = packages
        .get(name)
        .ok_or("E_PACKAGE_MISSING: package graph entry is missing")?;
    let namespace = package
        .exports
        .get(subpath)
        .ok_or("E_PACKAGE_NAMESPACE: subpath is not exported")?;
    let source = package
        .namespaces
        .get(namespace)
        .ok_or("E_PACKAGE_NAMESPACE: export namespace is missing")?;
    let target = package.directory.join(source);
    package.admit_source(&target)?;
    require_no_nested_manifest(&package.directory, &target)?;
    Ok((target, namespace.clone()))
}

/// Link explicitly named public scalar helpers and modules in a manifest-backed
/// single-package source graph. The resulting validated graph is lowered
/// to separate native Cranelift helper functions by the linked ABI builder.
/// This is a trusted, restricted scalar subset, not a general module loader.
pub fn parse(entry_path: &Path, source: ImportHeader<'_>) -> Result<Vec<ScalarFn>, String> {
    let (body, units) = load_linked_units(entry_path, source)?;
    functional_pipelines::parse_linked_native(&body, &units)
}

/// Resolve and read declared imports before selecting a typed lowering profile.
pub(crate) fn load_linked_units(entry_path: &Path, source: ImportHeader<'_>) -> Result<(String, Vec<LinkedUnit>), String> {
    load_source_graph(entry_path, source, MAX_MODULE_BYTES)
}

pub(crate) fn load_nominal_linked_units(
    entry_path: &Path,
    source: ImportHeader<'_>,
) -> Result<(String, Vec<LinkedUnit>), String> {
    load_source_graph(entry_path, source, MAX_NOMINAL_MODULE_BYTES)
}

fn load_source_graph(
    entry_path: &Path,
    source: ImportHeader<'_>,
    module_bytes: u64,
) -> Result<(String, Vec<LinkedUnit>), String> {
    // Modern cross-file semantics must not be silently enabled for the
    // historical .ores compatibility profile.
    if entry_path.extension().and_then(|ext| ext.to_str()) != Some("atto") {
        return Err("E_LINK_ENTRY_REQUIRES_ATTO".into());
    }
    // The non-Unix CLI fallback cannot prove ancestor no-follow confinement.
    // Do not accidentally advertise a secure linker on that platform.
    if !cfg!(unix) {
        return Err("E_LINK_PLATFORM_UNSUPPORTED".into());
    }
    let (body, imports) = split_entry(source)?;
    let entry = absolute_entry(entry_path)?;
    let root = match package_root(&entry) {
        Ok(root) => Some(root),
        Err(error) if error == "E_LINK_PACKAGE_ROOT_REQUIRED" && imports.iter().all(|import| import.library_source.is_some()) => None,
        Err(error) => return Err(error),
    };
    let mut packages = HashMap::new();
    if let Some(root) = &root {
        root.admit_source(&entry)?;
        collect_path_dependencies(root, &mut packages, &mut HashSet::new(), 0)?;
    }
    let mut graph = SourceGraph {
        packages: &packages,
        visiting: HashSet::from([entry.clone()]),
        edges: HashSet::new(),
        expanded_edges:0,
        module_bytes,
    };
    let units = graph.resolve(&entry, root.as_ref(), imports, 0)?;
    Ok((body, units))
}

struct SourceGraph<'a> {
    packages: &'a HashMap<String, PackageRoot>,
    visiting: HashSet<PathBuf>,
    edges: HashSet<(PathBuf,String)>,
    expanded_edges:usize,
    module_bytes: u64,
}

impl SourceGraph<'_> {
    fn resolve(
        &mut self,
        entry: &Path,
        root: Option<&PackageRoot>,
        imports: Vec<NamedImport>,
        depth: usize,
    ) -> Result<Vec<LinkedUnit>, String> {
        if depth > MAX_SOURCE_GRAPH_DEPTH {
            return Err("E_LINK_SOURCE_GRAPH_DEPTH".into());
        }
        let mut units = Vec::with_capacity(imports.len());
        for import in imports {
            self.expanded_edges += 1;
            self.edges.insert((entry.to_owned(),import.local_name.clone()));
            if self.edges.len() > MAX_SOURCE_GRAPH_EDGES || self.expanded_edges > MAX_EXPANDED_SOURCE_GRAPH_EDGES {
                return Err("E_LINK_SOURCE_GRAPH_LIMIT".into());
            }
            if let Some(text) = import.library_source {
                if self.module_bytes == MAX_MODULE_BYTES && (import.specifier.contains("alloc/string") || import.specifier.contains("std/json_text_object") || import.specifier.ends_with("std/fs") || import.specifier.ends_with("std/http") || import.specifier.ends_with("std/db/sqlite") || import.specifier.ends_with("std/stream") || import.specifier.ends_with("std/rx") || import.specifier.ends_with("std/flow")) {
                    return Err("E_LIBRARY_PROFILE_UNSUPPORTED: compiler-owned nominal module requires typed nominal lowering".into());
                }
                units.push(LinkedUnit {
                    kind: import.kind,
                    exported_name: import.exported_name,
                    local_name: import.local_name,
                    expected_namespace: None,
                    compiler_owned: true,
                    source: text.to_owned(),
                    imports: Vec::new(),
                    source_identity: None,
                });
                continue;
            }
            let root = root.ok_or("E_LINK_PACKAGE_ROOT_REQUIRED")?;
            let (path, namespace, owner) = if import.package {
                let (path, namespace) =
                    resolve_package_export(root, self.packages, &import.specifier)?;
                let (name, _) = import
                    .specifier
                    .split_once('/')
                    .ok_or("E_PACKAGE_NAMESPACE")?;
                let owner = self.packages.get(name).ok_or("E_PACKAGE_MISSING")?;
                (path, Some(namespace), owner)
            } else {
                (resolve_import(entry, root, &import.specifier)?, None, root)
            };
            // The scalar graph has no staged initializer SCC lowering. Detect
            // cycles using the resolved file identity, before reading a peer.
            if !self.visiting.insert(path.clone()) {
                return Err("E_LINK_CYCLIC_IMPORT_UNSUPPORTED".into());
            }
            let source = load_bounded(&path, self.module_bytes)?;
            let (source, imports) = match source_with_import_header(&source)? {
                Some(header) => split_entry(header)?,
                None => (source, Vec::new()),
            };
            let imports = self.resolve(&path, Some(owner), imports, depth + 1)?;
            self.visiting.remove(&path);
            units.push(LinkedUnit {
                kind: import.kind,
                exported_name: import.exported_name,
                local_name: import.local_name,
                expected_namespace: namespace,
                compiler_owned: false,
                source,
                imports,
                source_identity: Some(path),
            });
        }
        Ok(units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_http_namespace_alias_resolves_verified_unit() {
        for spelling in ["import namespace http as client from std.http;", "import ns http as client from std.http;", "import http as client from std.http;"] {
            let import=parse_import_line(spelling).expect("canonical namespace alias");
            assert_eq!(import.exported_name,"http");
            assert_eq!(import.local_name,"client");
            assert!(import.library_source.is_some());
        }
        assert!(parse_import_line("import namespace fs as client from std.http;").is_err());
        assert!(parse_import_line("import namespace client from std.http;").is_err());
        assert!(parse_import_line("import namespace client from std.unregistered;").is_err());
    }
    #[test]
    fn wildcard_routes_do_not_open_comments() {
        let header = "import a from \"./a.atto\";\n";
        let route = "val path = \"/files/*rest\"; // don't parse /* here\n";
        let input = format!("{header}{route}");
        let scanned = source_with_import_header(&input).unwrap().unwrap();
        let (body, imports) = split_entry(scanned).unwrap();
        assert_eq!(imports.len(), 1);
        assert_eq!(body, format!("\n{route}"));
        for newline in ["\r", "\u{85}", "\u{2028}", "\u{2029}"] {
            let hidden = format!("{header}// comment{newline}/*\nimport b from \"./b.atto\";\n*/");
            let scanned = source_with_import_header(&hidden).unwrap().unwrap();
            let (_, imports) = split_entry(scanned).unwrap();
            assert_eq!(imports.len(), 1, "hidden import admitted after {newline:?}");
        }
        for suffix in ["*/", "\"x\\\"/*\" /*", "\"unterminated/*"] {
            assert!(source_with_import_header(&format!("{header}{suffix}")).is_err());
        }
    }

    #[test]
    fn import_offsets_follow_lexical_line_boundaries() {
        for newline in ["\n", "\r", "\r\n", "\u{85}", "\u{2028}", "\u{2029}"] {
            let input = format!(
                "import a from \"./a.atto\";{newline}import b from \"./b.atto\";{newline}val text = `hello{newline}import c from \"./c.atto\";{newline}world`;"
            );
            let scanned = source_with_import_header(&input).unwrap().unwrap();
            let (body, imports) = split_entry(scanned).unwrap();
            assert_eq!(imports.len(), 2);
            assert!(body.contains("import c from"));
            let late = format!(
                "import a from \"./a.atto\";{newline}val x = 1;{newline}import b from \"./b.atto\";"
            );
            let scanned = source_with_import_header(&late).unwrap().unwrap();
            assert_eq!(
                split_entry(scanned).err().as_deref(),
                Some("E_LINK_IMPORT_ORDER")
            );
        }
    }

    #[test]
    fn all_invalid_path_spellings_fail_closed() {
        for path in [
            "+/src/lib/helpers.atto",
            "+src/../lib/helpers.atto",
            "+src//lib/helpers.atto",
            "+src\\lib\\helpers.atto",
            "+src/lib/helpers.ores",
            "+src/lib/./helpers.atto",
        ] {
            let result =
                parse_import_line(&format!("import helper from \"{path}\";")).and_then(|import| {
                    if let Some(suffix) = import.specifier.strip_prefix('+') {
                        checked_path_suffix(suffix).map(|_| ())
                    } else {
                        Err("E_LINK_UNSUPPORTED_IMPORT_KIND".into())
                    }
                });
            assert!(result.is_err(), "admitted invalid path {path}");
        }
    }
    #[test]
    fn duplicate_import_names_and_missing_imports_are_rejected() {
        assert!(
            source_with_import_header("fnc main(): int { return 42; }")
                .unwrap()
                .is_none()
        );
        let duplicate = "import a from \"./lib/a.atto\";\n\nimport a from \"./lib/b.atto\";\n\nfnc main(): int { return 42; }";
        let scanned = source_with_import_header(duplicate).unwrap().unwrap();
        assert!(split_entry(scanned).is_err());
    }
}
