//! Bounded, explicitly-authorized source graph for the trusted scalar JIT.
//! This is NOT a general Atto package resolver or a native tenant sandbox.
//! No fallback to ambient ORES_PATHS, user directories, or arbitrary imports.
use crate::frontend::{line_break_width, quoted_source::scan_quoted, skip_block_comment};
use crate::functional_pipelines;
use crate::functional_pipelines::{Fn as ScalarFn, LinkedImportKind, LinkedUnit};
use crate::open_source_file;
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_IMPORTS: usize = 8;
const MAX_MODULE_BYTES: u64 = 16 * 1024;
const MAX_MANIFEST_BYTES: u64 = 4096;
const MAX_SPECIFIER_BYTES: usize = 256;

struct NamedImport {
    kind: LinkedImportKind,
    exported_name: String,
    local_name: String,
    specifier: String,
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
    let (kind, remainder) = match remainder.strip_prefix("module ") {
        Some(selector) => (LinkedImportKind::Module, selector),
        None => (LinkedImportKind::Function, remainder),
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
    let raw = path
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix("\";"))
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    if raw.contains('"') || raw.len() > MAX_SPECIFIER_BYTES {
        return Err("E_LINK_PATH_SYNTAX".into());
    }
    if kind == LinkedImportKind::Module {
        let local = raw.trim_start_matches("./").trim_start_matches("../");
        let local = local
            .strip_prefix("+/")
            .unwrap_or_else(|| local.trim_start_matches('+'));
        if ["core", "alloc", "std", "atto", "ores"].iter().any(|root| {
            local == *root
                || local
                    .strip_prefix(root)
                    .is_some_and(|suffix| suffix.starts_with('.') || suffix.starts_with('/'))
        }) {
            return Err("E_LIBRARY_PROFILE_UNSUPPORTED: compiler-owned modules require verified profile lowering".into());
        }
    }
    Ok(NamedImport {
        kind,
        exported_name: exported_name.to_owned(),
        local_name: local_name.to_owned(),
        specifier: raw.to_owned(),
    })
}

// Use the same bounded comment and quoted-literal cursors as the frontend.
// Mask block comments before splitting directive lines, preserving offsets
// and preventing import-looking text inside comments from reaching the linker.
pub(crate) fn source_with_import_header(source: &str) -> Result<Option<Cow<'_, str>>, String> {
    if !source.contains("import ") {
        return Ok(None);
    }
    let bytes = source.as_bytes();
    let mut masked = None;
    let mut found_import = false;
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
        } else if matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        } else {
            found_import |= at_line_start && bytes[at..].starts_with(b"import ");
            at_line_start = false;
            at = if matches!(bytes[at], b'\'' | b'"' | b'`') {
                scan_quoted(source, at)?
            } else {
                at + 1
            };
        }
    }
    if !found_import {
        return Ok(None);
    }
    match masked {
        Some(output) => String::from_utf8(output)
            .map(|text| Some(Cow::Owned(text)))
            .map_err(|_| "E_LINK_INVALID_UTF8".into()),
        None => Ok(Some(Cow::Borrowed(source))),
    }
}

fn split_entry(source: &str) -> Result<(String, Vec<NamedImport>), String> {
    let mut stripped = String::with_capacity(source.len());
    let mut imports = Vec::new();
    let mut declarations_started = false;
    let mut unique = HashSet::new();
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("import ") {
            if declarations_started {
                return Err("E_LINK_IMPORT_ORDER".into());
            }
            if imports.len() >= MAX_IMPORTS {
                return Err("E_LINK_IMPORT_LIMIT".into());
            }
            let item = parse_import_line(trimmed)?;
            if !unique.insert(item.local_name.clone()) {
                return Err("E_LINK_DUP_BINDING".into());
            }
            imports.push(item);
            // A removed import must not merge two tokens across line boundaries.
            stripped.push('\n');
        } else {
            if !trimmed.is_empty() && !trimmed.starts_with("//") {
                declarations_started = true;
            }
            stripped.push_str(line);
        }
    }
    if imports.is_empty() {
        return Err("E_LINK_IMPORT_REQUIRED".into());
    }
    Ok((stripped, imports))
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
            "schema_version" | "package" | "project" | "source" | "entrypoints"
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
    let valid_name_part = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    let valid_name = if let Some(scoped) = name.strip_prefix('@') {
        let parts: Vec<_> = scoped.split('/').collect();
        package.is_some() && parts.len() == 3 && parts.into_iter().all(valid_name_part)
    } else {
        valid_name_part(name)
    };
    if !valid_name {
        return Err(INVALID.into());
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
    Ok(PackageRoot {
        directory: directory.to_path_buf(),
        source_roots,
        canonical: true,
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

/// Link explicitly named public scalar helpers and modules in a manifest-backed
/// single-package source graph. The resulting validated graph is lowered
/// to separate native Cranelift helper functions by the linked ABI builder.
/// This is a trusted, restricted scalar subset, not a general module loader.
pub fn parse(entry_path: &Path, source: &str) -> Result<Vec<ScalarFn>, String> {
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
    let root = package_root(&entry)?;
    root.admit_source(&entry)?;
    let mut units = Vec::with_capacity(imports.len());
    for import in imports {
        let path = resolve_import(&entry, &root, &import.specifier)?;
        let text = load_bounded(&path, MAX_MODULE_BYTES)?;
        units.push(LinkedUnit {
            kind: import.kind,
            exported_name: import.exported_name,
            local_name: import.local_name,
            source: text,
        });
    }
    functional_pipelines::parse_linked_native(&body, &units)
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(split_entry("fnc main(): int { return 42; }").is_err());
        assert!(
            split_entry(
                "import a from \"./lib/a.atto\";\n\
            import a from \"./lib/b.atto\";\n\
            fnc main(): int { return 42; }"
            )
            .is_err()
        );
    }
}
