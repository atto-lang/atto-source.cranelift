//! Bounded, explicitly-authorized source graph for the trusted scalar JIT.
//! Declared path dependencies are admitted for the linked scalar profile.
//! No fallback to ambient ORES_PATHS, user directories, or arbitrary imports.
use crate::frontend::{
    DEFAULT_NAMESPACE, line_break_width, quoted_source::scan_quoted, skip_block_comment,
};
#[path = "import_statement.rs"]
mod import_statement;

use crate::functional_pipelines;
use crate::functional_pipelines::{Fn as ScalarFn, LinkedImportKind, LinkedUnit};
use crate::open_source_file;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Imported names in one file.
const MAX_IMPORTS: usize = 64;
const MAX_MODULE_BYTES: u64 = 16 * 1024;
const MAX_NOMINAL_MODULE_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_GRAPH_EDGES: usize = 256;
const MAX_EXPANDED_SOURCE_GRAPH_EDGES: usize = 1024;
const MAX_SOURCE_GRAPH_DEPTH: usize = 16;
const MAX_MANIFEST_BYTES: u64 = 4096;
const MAX_SPECIFIER_BYTES: usize = 256;
const MAX_PACKAGES: usize = 128;
/// Folders and files looked at to find the files of one namespace.
const MAX_PACKAGE_ENTRIES: usize = 4096;

struct NamedImport {
    kind: LinkedImportKind,
    exported_name: String,
    local_name: String,
    specifier: String,
    package: bool,
    library_source: Option<&'static str>,
    shared_unit: Option<(&'static str, &'static str)>,
}

impl NamedImport {
    /// Comes with the compiler, so it needs no package.
    fn built_in(&self) -> bool {
        self.library_source.is_some() || self.shared_unit.is_some()
    }
    /// What no other import of the file may have as well: the local name. Two
    /// extensions may share one, because the receiver of a call tells them apart.
    fn binding(&self) -> String {
        if self.kind == LinkedImportKind::Type("extension") {
            let Self {
                exported_name,
                local_name,
                specifier,
                ..
            } = self;
            return format!("extension {exported_name} {local_name} {specifier}");
        }
        self.local_name.clone()
    }
}

/// Exact compiler-owned policy sources from the shared stdlib lock. The two
/// historical layer aliases resolve to the same embedded pure core source.
fn library_source(specifier: &str) -> Option<&'static str> {
    let selector = specifier.strip_prefix("atto.").unwrap_or(specifier);
    let selector = selector.strip_suffix(".atto").unwrap_or(selector);
    match selector {
        "core/budget_growth_v2" | "alloc/budget_growth_v2" => {
            Some(include_str!("../stdlib/core/budget_growth_v2.atto"))
        }
        "core/html_text_width_v1" | "std/html_text_width_v1" => {
            Some(include_str!("../stdlib/core/html_text_width_v1.atto"))
        }
        "core/utf8_width_v1" => Some(include_str!("../stdlib/core/utf8_width_v1.atto")),
        // These compiler-owned namespace interfaces carry only a trusted
        // typed provider binding. Their operations require native admission.
        "std/rx" => Some("define pub module rx as end"),
        "std/flow" => Some("define pub module flow as end"),
        "std/db/sqlite" => Some("define pub module sqlite as end"),
        "std/json_text_object" => Some(include_str!("../stdlib/std/json_text_object.atto")),
        "alloc/string" => Some(include_str!("../stdlib/alloc/string.atto")),
        _ => None,
    }
}

// Every file of vendor/atto-stdlib/lock.json, by its name in
// atto-common-source: ("alloc/map", source), sorted. The build script writes it
// (shared_unit_table.rs).
include!(concat!(env!("OUT_DIR"), "/shared_units.rs"));

/// A file of the shared library, for `from "atto.alloc/map"`. It is ordinary
/// .atto source without special rights.
fn shared_unit(specifier: &str) -> Option<(&'static str, &'static str)> {
    let selector = specifier.strip_prefix("atto.").unwrap_or(specifier);
    let selector = match selector.strip_suffix(".atto").unwrap_or(selector) {
        // The specification and the other compilers call this file std.task.
        "std/task" => "alloc/task",
        selector => selector,
    };
    let found = SHARED_UNITS.binary_search_by_key(&selector, |(name, _)| name);
    found.ok().map(|index| SHARED_UNITS[index])
}

/// The one module of a library file that has no module `name`.
fn only_module(source: &str, name: &str) -> Result<Option<String>, String> {
    let modules = declared_names(source)?.1;
    let other = modules.len() == 1 && !modules.contains(name);
    Ok(other.then(|| modules.into_iter().next()).flatten())
}

/// The path of a library name with dots: `std.future` is `atto.std/future`
/// (atto-spec language/static-imports-v2.md). None for any other source.
fn library_path(name: &str) -> Option<String> {
    let (layer, unit) = name.split_once('.')?;
    let part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let library = matches!(layer, "core" | "alloc" | "std" | "actor")
        && !matches!(unit, "atto" | "ores")
        && unit.split('.').count() < 8
        && unit.split('.').all(part);
    library.then(|| format!("atto.{layer}/{}", unit.replace('.', "/")))
}

fn valid_identifier(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// The kind of an import that selects one type, and the keyword that declares
/// it. One or several names use the same kind (atto-spec import-selectors-v1).
fn type_import(line: &str) -> Result<Option<(LinkedImportKind, &str)>, String> {
    let Some((word, rest)) = line.split_once(' ') else {
        return Ok(None);
    };
    // `import types from "./x.atto";` selects a function of that name.
    if rest.starts_with("from ") || rest.starts_with("as ") {
        return Ok(None);
    }
    let keyword = match word {
        "class" | "classes" => "class",
        "struct" | "structs" => "struct",
        "interface" | "interfaces" => "interface",
        "actor" | "actors" => "actor",
        "enum" | "enums" => "enum",
        "type" | "types" => "type",
        "const" | "consts" => "const",
        // `import extension from "./x.atto";` was decided above.
        "extension" => "extension",
        "trait" | "traits" | "impl" | "impls" => {
            return Err(format!(
                "E_LINK_UNSUPPORTED_IMPORT_KIND: `import {word}` is not supported yet"
            ));
        }
        _ => return Ok(None),
    };
    Ok(Some((LinkedImportKind::Type(keyword), rest)))
}

const DEFAULT_SOURCE: &str = "E_IMPORT_DEFAULT: only a whole package has a default namespace; write `import default as name from pkg '@org.team.name';`";

/// Checks `import default as x from pkg '...'`, which selects the default
/// namespace of a package (atto-spec default-namespace-and-reexports-v1).
fn default_import(selector: &str, type_import: bool) -> Result<(), String> {
    let mut words = selector.split(' ');
    let mut word = words.next();
    let kind = type_import || matches!(word, Some("module" | "fnc"));
    if kind || matches!(word, Some("namespace" | "ns")) {
        word = words.next();
    }
    if word != Some(DEFAULT_NAMESPACE) {
        return Ok(());
    }
    if kind {
        return Err("E_IMPORT_DEFAULT: `default` is a namespace; write `import default as name from pkg ...`".into());
    }
    let (names, path) = selector
        .split_once(" from ")
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    if !path.starts_with("pkg ") {
        return Err(DEFAULT_SOURCE.into());
    }
    if !names.contains(" as ") {
        return Err("E_IMPORT_DEFAULT: the default namespace has no name of its own; write `import default as name from pkg ...`".into());
    }
    Ok(())
}

fn parse_import_line(line: &str) -> Result<NamedImport, String> {
    let line = line.trim();
    let remainder = line.strip_prefix("import ").ok_or("E_LINK_IMPORT_SYNTAX")?;
    let plurals = [
        ("modules ", "module "),
        ("namespaces ", "namespace "),
        ("fncs ", "fnc "),
    ];
    let singular = plurals.iter().find_map(|(plural, singular)| {
        let rest = remainder.strip_prefix(plural)?;
        let bare = rest.starts_with("from ") || rest.starts_with("as ");
        (!bare).then(|| format!("{singular}{rest}"))
    });
    let remainder = singular.as_deref().unwrap_or(remainder);
    let type_import = type_import(remainder)?;
    default_import(remainder, type_import.is_some())?;
    let namespace_prefix = remainder
        .strip_prefix("namespace ")
        .or_else(|| remainder.strip_prefix("ns "));
    let builtin_selector = remainder
        .split_once(" from ")
        .map(|(_, path)| path.trim_end_matches(';').trim_matches(['\'', '"']))
        .is_some_and(|path| {
            ["core.", "alloc.", "std."]
                .iter()
                .any(|prefix| path.starts_with(prefix))
        });
    // A selector of a package without a kind names a namespace.
    let package_namespace = type_import.is_none()
        && !remainder.starts_with("module ")
        && !remainder.starts_with("fnc ")
        && remainder
            .split_once(" from ")
            .is_some_and(|(_, path)| path.starts_with("pkg "));
    // `import namespace x from "./file.atto";` binds a file's public
    // declarations; every other namespace selector names a library unit.
    let file_namespace = package_namespace
        || namespace_prefix
            .and_then(|rest| rest.split_once(" from "))
            .map(|(_, path)| path.trim_start().trim_start_matches(['"', '\'']))
            .is_some_and(|path| {
                ["./", "../", "+"]
                    .iter()
                    .any(|prefix| path.starts_with(prefix))
            });
    let namespace = (namespace_prefix.is_some() && !file_namespace)
        || (builtin_selector
            && type_import.is_none()
            && !remainder.starts_with("module ")
            && !remainder.starts_with("fnc "));
    let remainder = namespace_prefix.unwrap_or(remainder);
    let (kind, remainder) = match remainder.strip_prefix("module ") {
        Some(selector) => (LinkedImportKind::Module, selector),
        None if type_import.is_some() => type_import.ok_or("E_LINK_IMPORT_SYNTAX")?,
        None if file_namespace => (LinkedImportKind::Namespace, remainder),
        None if namespace => (LinkedImportKind::Module, remainder),
        None => (
            LinkedImportKind::Function,
            remainder.strip_prefix("fnc ").unwrap_or(remainder),
        ),
    };
    let (name, path) = remainder
        .split_once(" from ")
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    let (exported_name, alias) = match name.split_once(" as ") {
        Some((exported, alias)) => (exported, Some(alias)),
        None => (name, None),
    };
    let (package, path) = match path.strip_prefix("pkg ") {
        Some(selector) => (true, selector),
        None => (false, path),
    };
    let one_declaration = matches!(kind, LinkedImportKind::Function | LinkedImportKind::Type(_));
    // `import class ns1.Client` binds `Client`; a module binds its whole path.
    let local_name = alias.unwrap_or_else(|| match exported_name.rsplit_once('.') {
        Some((_, last)) if one_declaration => last,
        _ => exported_name,
    });
    // Only a module may have a dotted name, and a name of another package has
    // its namespace in front. An alias is always one identifier.
    let dotted = kind == LinkedImportKind::Module && !namespace
        || kind != LinkedImportKind::Module && package;
    let valid_export = if dotted {
        crate::module_names::valid(exported_name)
    } else {
        valid_identifier(exported_name)
    };
    if !valid_export || !alias.is_none_or(valid_identifier) {
        return Err("E_LINK_IMPORT_NAME".into());
    }
    if functional_pipelines::reserved_sum_name(exported_name)
        || functional_pipelines::reserved_sum_name(local_name)
    {
        return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
    }
    if namespace && package {
        return Err("E_LINK_PACKAGE_SELECTOR_UNSUPPORTED".into());
    }
    let literal = path.strip_suffix(';').ok_or("E_LINK_IMPORT_SYNTAX")?.trim();
    let raw = literal
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .or_else(|| {
            if package || namespace || file_namespace {
                literal
                    .strip_prefix('\'')
                    .and_then(|p| p.strip_suffix('\''))
            } else {
                None
            }
        })
        .or_else(|| (namespace || !package && library_path(literal).is_some()).then_some(literal))
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    let canonical;
    let raw = if namespace {
        let (layer, unit) = raw.split_once('.').ok_or("E_LIBRARY_PROFILE_UNSUPPORTED")?;
        if !matches!(layer, "core" | "alloc" | "std") || !unit.split('.').all(valid_identifier) {
            return Err("E_LIBRARY_PROFILE_UNSUPPORTED: namespace must match its compiler-owned library unit".into());
        }
        let unit_name = unit
            .rsplit('.')
            .next()
            .ok_or("E_LIBRARY_PROFILE_UNSUPPORTED")?;
        if unit_name != exported_name {
            return Err("E_LIBRARY_PROFILE_UNSUPPORTED: namespace selector does not match its compiler-owned unit".into());
        }
        canonical = format!("atto.{layer}/{}", unit.replace('.', "/"));
        &canonical
    } else if let Some(path) = library_path(raw).filter(|_| !package) {
        canonical = path;
        &canonical
    } else {
        raw
    };
    if raw.contains(['"', '\'']) || raw.len() > MAX_SPECIFIER_BYTES {
        return Err("E_LINK_PATH_SYNTAX".into());
    }
    if package_namespace && raw.contains('/') {
        if exported_name == DEFAULT_NAMESPACE {
            return Err(DEFAULT_SOURCE.into());
        }
        return Err("E_LINK_PACKAGE_SELECTOR_UNSUPPORTED".into());
    }
    let library_source = if !package && kind == LinkedImportKind::Module {
        library_source(raw)
    } else {
        None
    };
    let shared_unit = if package || library_source.is_some() {
        None
    } else {
        shared_unit(raw)
    };
    // `import task from std.task;` names the file. Its module has another name.
    let only_module = match shared_unit {
        Some((_, source)) if namespace => only_module(source, exported_name)?,
        _ => None,
    };
    if !package
        && library_source.is_none()
        && shared_unit.is_none()
        && ["core", "alloc", "std", "atto", "ores"].iter().any(|root| {
            raw == *root
                || raw
                    .strip_prefix(root)
                    .is_some_and(|suffix| suffix.starts_with('.') || suffix.starts_with('/'))
        })
    {
        return Err("E_LIBRARY_PROFILE_UNSUPPORTED: compiler-owned modules require verified profile lowering".into());
    }
    Ok(NamedImport {
        kind,
        exported_name: only_module.unwrap_or_else(|| exported_name.to_owned()),
        local_name: local_name.to_owned(),
        specifier: raw.to_owned(),
        package,
        library_source,
        shared_unit,
    })
}

// Use the same bounded comment and quoted-literal cursors as the frontend.
// Mask block comments before splitting directive lines, preserving offsets
// and preventing import-looking text inside comments from reaching the linker.
pub(crate) struct ImportHeader<'a> {
    source: Cow<'a, str>,
    offsets: Vec<usize>,
    /// Where each `export ... from "./x.atto";` starts.
    reexports: Vec<usize>,
}

pub(crate) fn source_with_import_header(source: &str) -> Result<Option<ImportHeader<'_>>, String> {
    if !source.contains("import") && !source.contains("export") {
        return Ok(None);
    }
    let bytes = source.as_bytes();
    let mut masked = None;
    let mut offsets = Vec::new();
    let mut exports = Vec::new();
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
            let import = bytes[at..].strip_prefix(b"import");
            if at_line_start
                && import
                    .and_then(<[u8]>::first)
                    .is_some_and(u8::is_ascii_whitespace)
            {
                if offsets.len() == MAX_IMPORTS {
                    return Err("E_LINK_IMPORT_LIMIT".into());
                }
                offsets.push(at);
            }
            // The parser refuses one that is not at the top level of the file.
            let export = bytes[at..].strip_prefix(b"export");
            let inside = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.');
            if !(at > 0 && inside(bytes[at - 1]))
                && export
                    .and_then(<[u8]>::first)
                    .is_some_and(u8::is_ascii_whitespace)
            {
                exports.push(at);
            }
            at_line_start = false;
            at = if matches!(bytes[at], b'\'' | b'"' | b'`') {
                scan_quoted(source, at)?
            } else {
                at + 1
            };
        }
    }
    if offsets.is_empty() && exports.is_empty() {
        return Ok(None);
    }
    let source = match masked {
        Some(output) => Cow::Owned(String::from_utf8(output).map_err(|_| "E_LINK_INVALID_UTF8")?),
        None => Cow::Borrowed(source),
    };
    // The parser reads a plain `export pub name;` by itself.
    exports.retain(|at| {
        import_statement::read(&source, *at).is_ok_and(|(text, _)| text.contains(" from "))
    });
    if offsets.is_empty() && exports.is_empty() {
        return Ok(None);
    }
    Ok(Some(ImportHeader {
        source,
        offsets,
        reexports: exports,
    }))
}

/// The names that a file publishes from other files, with the published name as
/// the local one, and where their statements are (atto-spec
/// default-namespace-and-reexports-v1, section 5).
fn reexported(
    header: &ImportHeader<'_>,
) -> Result<(Vec<NamedImport>, Vec<std::ops::Range<usize>>), String> {
    let mut names = Vec::new();
    let mut statements = Vec::new();
    for start in &header.reexports {
        let (statement, end) = import_statement::read(&header.source, *start)?;
        statements.push(*start..end);
        let rest = statement.strip_prefix("export ").unwrap_or(&statement);
        let rest = rest.strip_prefix("pub").unwrap_or(rest).trim_start();
        // The frontend checks what is written between the brackets.
        let rest = match rest.strip_prefix('[') {
            Some(package) => package
                .split_once(']')
                .map_or("", |(_, rest)| rest)
                .trim_start(),
            None => rest,
        };
        if rest.starts_with("namespace ") || rest.starts_with("ns ") || rest.starts_with('*') {
            return Err(
                "E_EXPORT: name each declaration; a namespace or `*` cannot be re-exported".into(),
            );
        }
        for line in import_statement::split(&format!("import {rest}"))? {
            let item = parse_import_line(&line.replace('\'', "\""))?;
            let file = ["./", "../", "+"]
                .iter()
                .any(|prefix| item.specifier.starts_with(prefix));
            if item.package || item.built_in() || !file {
                return Err("E_EXPORT: only a file of the same package can be re-exported".into());
            }
            names.push(item);
        }
    }
    if names.len() > MAX_IMPORTS {
        return Err("E_LINK_IMPORT_LIMIT".into());
    }
    Ok((names, statements))
}

fn split_entry(header: ImportHeader<'_>) -> Result<(String, Vec<NamedImport>), String> {
    let (reexports, _) = reexported(&header)?;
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
        let mut next = end + line_break_width(bytes, end);
        if let Some(offset) = offsets.next_if(|offset| *offset < end) {
            if declarations_started {
                return Err("E_LINK_IMPORT_ORDER".into());
            }
            let (statement, after) = import_statement::read(source, offset)?;
            while end < after || end < source.len() && line_break_width(bytes, end) == 0 {
                end += 1;
            }
            next = end + line_break_width(bytes, end);
            let rest = source[after..end].trim();
            if !rest.is_empty() && !rest.starts_with("//") {
                return Err("E_LINK_IMPORT_SYNTAX: an import ends its line".into());
            }
            for import in import_statement::split(&statement)? {
                let item = parse_import_line(&import)?;
                if !unique.insert(item.binding()) {
                    return Err("E_LINK_DUP_BINDING".into());
                }
                imports.push(item);
            }
            if imports.len() > MAX_IMPORTS {
                return Err("E_LINK_IMPORT_LIMIT".into());
            }
            // Keep the line breaks, so that later lines keep their numbers and
            // a removed import cannot merge tokens.
            stripped.extend(
                source[start..next]
                    .chars()
                    .filter(|c| matches!(c, '\r' | '\n')),
            );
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
    // No import can spell these names. The frontend counts in the same order.
    imports.extend(reexports.into_iter().enumerate().map(|(at, mut item)| {
        item.local_name = format!("$export{at}");
        item
    }));
    Ok((stripped, imports))
}

// A file may declare its namespace before the static import header. Leave
// the namespace tokens intact for the declaration and export checkers.
fn namespace_header(line: &str) -> bool {
    let code = line.split_once("//").map_or(line, |(code, _)| code).trim();
    if ["default", "folder", "file"]
        .iter()
        .any(|kind| code == format!("use {kind} namespace;"))
    {
        return true;
    }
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

/// A source file as it is written, also if it has an event-sourced actor.
#[allow(dead_code)] // For compilers that also run the actor.
pub(crate) fn load_source(path: &Path) -> Result<String, String> {
    load_bounded(path, MAX_NOMINAL_MODULE_BYTES)
}

/// A source file as the files that import it see it.
fn load_module(path: &Path, max: u64) -> Result<String, String> {
    let source = load_bounded(path, max)?;
    Ok(offered(&source)?.unwrap_or(source))
}

/// What a file offers instead of its own text, if it has an event-sourced actor.
fn offered(source: &str) -> Result<Option<String>, String> {
    if !source.contains("EventSourced") {
        return Ok(None);
    }
    crate::event_sourced_calls::callable(source, &words(source)?)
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

pub(crate) fn absolute_entry(path: &Path) -> Result<PathBuf, String> {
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

#[derive(Clone)]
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
                | "toolchain"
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
    if let Some(toolchain) = read_table("toolchain")? {
        check_toolchain(toolchain)?;
    }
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
            if namespace == DEFAULT_NAMESPACE || !namespaces.contains_key(namespace) {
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

/// Checks the form of `[toolchain]` (atto-spec toolchain-requirements-v1). The
/// versions are not compared: `attoc` names another compiler than this one.
fn check_toolchain(table: &toml::Table) -> Result<(), String> {
    for (key, value) in table {
        if !matches!(key.as_str(), "attoc" | "atto") {
            return Err(format!(
                "E_PACKAGE_MANIFEST: unknown [toolchain] key '{key}'; only attoc and atto are allowed"
            ));
        }
        if !value.as_str().is_some_and(valid_tool_requirement) {
            return Err(format!(
                "E_PACKAGE_MANIFEST: [toolchain].{key} needs a version requirement, such as \"^0.2\", \">=0.2, <0.4\", \"1.26\" or \"0.2.5\""
            ));
        }
    }
    Ok(())
}

fn valid_tool_requirement(text: &str) -> bool {
    const SIGNS: [&str; 7] = [">=", "<=", ">", "<", "=", "~", "^"];
    let text = text.trim();
    matches!(text, "*" | "x" | "X" | "latest")
        || text.split(',').count() <= 32
            && text.split(',').all(|part| {
                let part = part.trim_matches(' ');
                let version = SIGNS.iter().find_map(|sign| part.strip_prefix(sign));
                valid_tool_version(version.unwrap_or(part).trim_start_matches(' '))
            })
}

/// One to three numbers, of which the last ones may be `*`. Only three numbers
/// can have a prerelease and build metadata.
fn valid_tool_version(text: &str) -> bool {
    let is_number = |part: &str| {
        part.bytes().all(|byte| byte.is_ascii_digit())
            && (part.len() == 1 || !part.starts_with('0'))
            && part.parse::<u64>().is_ok()
    };
    let is_word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    // A number in a prerelease has no size limit, but no extra zero either.
    let is_prerelease = |part: &str| {
        is_word(part)
            && (part.len() == 1
                || !part.starts_with('0')
                || part.bytes().any(|byte| !byte.is_ascii_digit()))
    };
    let (rest, build) = text
        .split_once('+')
        .map_or((text, None), |(rest, build)| (rest, Some(build)));
    let (numbers, prerelease) = rest
        .split_once('-')
        .map_or((rest, None), |(rest, pre)| (rest, Some(pre)));
    let parts = numbers.split('.').collect::<Vec<_>>();
    let count = parts.iter().take_while(|part| is_number(part)).count();
    (1..=3).contains(&count)
        && parts.len() <= 3
        && parts[count..]
            .iter()
            .all(|part| matches!(*part, "*" | "x" | "X"))
        && (count == 3 || prerelease.is_none() && build.is_none())
        && prerelease.is_none_or(|text| text.split('.').all(is_prerelease))
        && build.is_none_or(|text| text.split('.').all(is_word))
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

/// Reads what `owner` depends on. `open` holds the packages that the walk is in,
/// from the root down. Packages may depend on each other: `cycles` gets one way
/// round for each dependency that leads back to an open package.
fn collect_path_dependencies(
    owner: &PackageRoot,
    packages: &mut HashMap<String, PackageRoot>,
    open: &mut Vec<(String, PathBuf)>,
    cycles: &mut Vec<String>,
) -> Result<(), String> {
    open.push((owner.name.clone(), owner.directory.clone()));
    // In name order, so that the same graph always gives the same warnings.
    let mut dependencies: Vec<_> = owner.dependencies.iter().collect();
    dependencies.sort();
    for (name, path) in dependencies {
        let directory = dependency_directory(&owner.directory, path)?;
        let from = open.iter().position(|(known, _)| known == name);
        let known = from.map(|at| &open[at].1);
        if let Some(known) = known.or_else(|| packages.get(name).map(|known| &known.directory)) {
            if *known != directory {
                return Err("E_PACKAGE_DUPLICATE: package name resolves to multiple roots".into());
            }
            if *name == owner.name {
                return Err(format!("E_PACKAGE_CYCLE: '{name}' depends on itself"));
            }
            if let Some(at) = from {
                let mut way: Vec<_> = open[at..].iter().map(|(name, _)| name.as_str()).collect();
                way.push(name);
                cycles.push(way.join(" -> "));
            }
            continue;
        }
        if packages.len() + open.len() >= MAX_PACKAGES {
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
        collect_path_dependencies(&dependency, packages, open, cycles)?;
        packages.insert(name.clone(), dependency);
    }
    open.pop();
    Ok(())
}

/// Packages that depend on each other compile, but the registry refuses them.
/// One compilation can load its graph more than once and warns once.
fn warn_of_cycles(cycles: Vec<String>) {
    static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap_or_else(|lock| lock.into_inner());
    for way in cycles {
        if !warned.contains(&way) {
            eprintln!(
                "warning: W_PACKAGE_CYCLE: {way}; packages that depend on each other cannot be published"
            );
            warned.push(way);
        }
    }
}

fn resolve_package_export(
    importer: &PackageRoot,
    packages: &HashMap<String, PackageRoot>,
    selector: &str,
) -> Result<(PathBuf, String), String> {
    let (name, subpath) = selector
        .split_once('/')
        .ok_or("E_PACKAGE_NAMESPACE: module selector requires an exported subpath")?;
    let package = dependency(importer, packages, name)?;
    checked_relative_path(subpath)?;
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

/// How a source file chooses its namespace.
#[derive(Debug, Eq, PartialEq)]
enum Header {
    Named(String),
    Default,
    Folder,
    File,
    Omitted,
}

/// The words of a source file outside comments and quoted text; `a.b` is one.
fn words(source: &str) -> Result<Vec<&str>, String> {
    let bytes = source.as_bytes();
    let mut words: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"//") {
            while at < bytes.len() && line_break_width(bytes, at) == 0 {
                at += 1;
            }
        } else if bytes[at..].starts_with(b"/*") {
            at = skip_block_comment(bytes, at)?;
        } else if matches!(bytes[at], b'\'' | b'"' | b'`') {
            at = scan_quoted(source, at)?;
        } else if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            let start = at;
            while at < bytes.len()
                && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'_' | b'.'))
            {
                at += 1;
            }
            words.push(&source[start..at]);
        } else {
            at += 1;
        }
    }
    Ok(words)
}

/// A source file's namespace header and the modules it declares, without parsing
/// the rest. The frontend still checks what is imported.
fn declared_names(source: &str) -> Result<(Header, HashSet<String>), String> {
    let words = words(source)?;
    let mut names = HashSet::new();
    for (at, word) in words.iter().enumerate() {
        // Another file may use the same name for an `internal` module.
        let before = &words[..at];
        let declares = matches!(
            before,
            [.., "define", "module"]
                | [.., "define", "pub", "module"]
                | [.., "define", "pub", "pkg", "module"]
        );
        if declares && !matches!(before, [.., "internal", "define", "module"]) {
            names.insert((*word).to_owned());
        }
    }
    let header = match words[..] {
        ["namespace", name, ..] | ["use", "namespace", name, ..] => Header::Named(name.to_owned()),
        ["use", "default", "namespace", ..] => Header::Default,
        ["use", "folder", "namespace", ..] => Header::Folder,
        ["use", "file", "namespace", ..] => Header::File,
        _ => Header::Omitted,
    };
    Ok((header, names))
}

/// The dotted name of a file's namespace, empty for the package's default one.
/// A file without a header is in the namespace of its folder. `None` is a scope
/// of the file's own (atto-spec 2026-12-31-folder-namespaces).
fn namespace_of(package: &PackageRoot, path: &Path, header: &Header) -> Option<String> {
    let default_entry = package
        .namespaces
        .get(DEFAULT_NAMESPACE)
        .is_some_and(|entry| package.directory.join(entry) == path);
    match header {
        Header::Named(name) => Some(name.clone()),
        Header::Default => Some(String::new()),
        Header::File => None,
        Header::Omitted if default_entry => Some(String::new()),
        // The older manifests know no folder namespaces.
        Header::Omitted | Header::Folder if !package.canonical => None,
        Header::Omitted | Header::Folder => {
            let folder = path.parent()?.strip_prefix(&package.directory).ok()?;
            let names: Vec<_> = folder
                .components()
                .map(|part| part.as_os_str().to_string_lossy().replace('-', "_"))
                .collect();
            Some(names.join("."))
        }
    }
}

/// Checks that a file the manifest publishes as `key` is in that namespace. The
/// key of a folder namespace may be shorter than the folder's path. Returns the
/// header that the frontend has to find.
fn published_header(
    package: &PackageRoot,
    path: &Path,
    source: &str,
    key: String,
) -> Result<String, String> {
    let (header, _) = declared_names(source)?;
    let in_default = namespace_of(package, path, &header).is_some_and(|name| name.is_empty());
    let matches = match &header {
        Header::Named(name) => *name == key && key != DEFAULT_NAMESPACE,
        Header::File => false,
        _ => in_default == (key == DEFAULT_NAMESPACE),
    };
    if !matches {
        return Err(format!(
            "E_PACKAGE_NAMESPACE: {} is not in the namespace {key} that the manifest names",
            path.display()
        ));
    }
    Ok(match header {
        Header::Named(name) => name,
        _ => DEFAULT_NAMESPACE.to_owned(),
    })
}

/// Whether a file seems to declare `name` as an import of `kind` needs it. The
/// frontend checks the declaration itself.
fn declares(source: &str, kind: LinkedImportKind, name: &str) -> Result<bool, String> {
    let mut text = Cow::Borrowed(source);
    if let Some(header) = source_with_import_header(source)? {
        let (names, statements) = reexported(&header)?;
        let mut names = names.iter();
        if names.any(|item| item.kind == kind && item.local_name == name) {
            return Ok(true);
        }
        // The names in such a statement are not declared here.
        for statement in statements.into_iter().rev() {
            text.to_mut().replace_range(statement, "");
        }
    }
    let source = text.as_ref();
    let keyword = match kind {
        LinkedImportKind::Function => "fnc",
        LinkedImportKind::Type(keyword) => keyword,
        LinkedImportKind::Module | LinkedImportKind::Namespace => {
            return Ok(declared_names(source)?.1.contains(name));
        }
    };
    let words = words(source)?;
    if keyword == "const" {
        return Ok(constants(&words).any(|constant| constant == name));
    }
    if keyword == "extension" {
        // The receiver is `T self`, `self: T` or `mut self: T`.
        let mut declared = words.windows(2).enumerate().filter_map(|(at, pair)| {
            let after = at + 4 + usize::from(words.get(at + 2) == Some(&"mut"));
            (*pair == ["extension", "mtd"]).then(|| words.get(after))?
        });
        return Ok(declared.any(|word| *word == name));
    }
    Ok(words.windows(2).any(|pair| *pair == [keyword, name]))
}

/// A package that the importer's manifest declares.
fn dependency<'p>(
    importer: &PackageRoot,
    packages: &'p HashMap<String, PackageRoot>,
    name: &str,
) -> Result<&'p PackageRoot, String> {
    if !valid_scoped_name(name) || !importer.dependencies.contains_key(name) {
        return Err("E_PACKAGE_UNDECLARED: package dependency must be declared".into());
    }
    packages
        .get(name)
        .ok_or_else(|| "E_PACKAGE_MISSING: package graph entry is missing".into())
}

/// The names that a source text uses as `alias.name`, where the alias may have
/// dots itself. Comments and plain strings hold no uses, templates may.
fn names_used_through<'s>(alias: &str, source: &'s str) -> Result<HashSet<&'s str>, String> {
    let mut tokens = Vec::new();
    name_tokens(source, false, &mut tokens)?;
    let alias: Vec<&str> = alias.split('.').flat_map(|part| [".", part]).collect();
    let alias = &alias[1..];
    let uses = (0..tokens.len()).filter_map(|at| {
        if !tokens[at..]
            .iter()
            .zip(alias)
            .all(|(token, part)| token == part)
        {
            return None;
        }
        let rest = tokens.get(at + alias.len()..)?;
        // `(alias).name` is the same.
        let open = tokens[..at].iter().rev().take_while(|token| **token == "(");
        let closed = rest.iter().take_while(|token| **token == ")").count();
        let before = at.checked_sub(1).map(|before| tokens[before]);
        match &rest[closed..] {
            [".", name, ..] if before != Some(".") && closed <= open.count() => Some(*name),
            _ => None,
        }
    });
    Ok(uses.collect())
}

/// The words of a source text and every other character that is not a space. A
/// string is the token `"`; the text of a template is read like source.
fn name_tokens<'s>(
    source: &'s str,
    template: bool,
    tokens: &mut Vec<&'s str>,
) -> Result<(), String> {
    let bytes = source.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        if !template && bytes[at..].starts_with(b"//") {
            while at < bytes.len() && line_break_width(bytes, at) == 0 {
                at += 1;
            }
        } else if !template && bytes[at..].starts_with(b"/*") {
            at = skip_block_comment(bytes, at)?;
        } else if !template && matches!(bytes[at], b'\'' | b'"' | b'`') {
            at = scan_quoted(source, at)?;
            tokens.push("\"");
            if bytes[start] == b'`' {
                name_tokens(&source[start..at], true, tokens)?;
                tokens.push("\"");
            }
        } else if word(bytes[at]) {
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
            tokens.push(&source[start..at]);
        } else {
            at += source[at..].chars().next().map_or(1, char::len_utf8);
            if !bytes[start].is_ascii_whitespace() {
                tokens.push(&source[start..at]);
            }
        }
    }
    Ok(())
}

/// The names that a file offers to other packages, each up to its first dot.
/// `None` for a file that does not parse, which its import reports.
fn published_names(source: &str) -> Option<Vec<String>> {
    let body = match source_with_import_header(source).ok()? {
        Some(header) => split_entry(header).ok()?.0,
        None => source.to_owned(),
    };
    crate::nominal_frontend::published_names(&body).ok()
}

/// The files that `import namespace` of a package needs: the one that the
/// manifest names, and the others of that namespace that publish a name in
/// `used`. A file that does not parse is needed, so that its error is reported,
/// unless it is one of those being read.
fn namespace_files(
    package: &PackageRoot,
    namespace: &str,
    used: &HashSet<&str>,
    reading: &HashSet<PathBuf>,
    module_bytes: u64,
) -> Result<Vec<PathBuf>, String> {
    let name = &package.name;
    let Some(entry) = package.namespaces.get(namespace) else {
        let mut published: Vec<_> = package.namespaces.keys().map(String::as_str).collect();
        published.sort_unstable();
        let published = if published.is_empty() {
            "publishes none".to_owned()
        } else {
            format!("publishes {}", published.join(", "))
        };
        return Err(format!(
            "E_PACKAGE_NAMESPACE: {name} has no namespace {namespace}; it {published}"
        ));
    };
    let entry = package.directory.join(entry);
    package.admit_source(&entry)?;
    require_no_nested_manifest(&package.directory, &entry)?;
    let source = load_module(&entry, module_bytes)?;
    // The entry's own header is checked first, for the better message.
    published_header(package, &entry, &source, namespace.to_owned())?;
    let (header, _) = declared_names(&source)?;
    let mut files = vec![entry];
    let Some(scope) = namespace_of(package, &files[0], &header) else {
        return Ok(files);
    };
    let scope = scope_name(package, &scope);
    // A member and a namespace cannot both be `name.member` of the package.
    let others: HashSet<&str> = package
        .namespaces
        .keys()
        .filter(|other| namespace == DEFAULT_NAMESPACE && *other != namespace)
        .filter_map(|other| other.split('.').next())
        .collect();
    let check = |names: &Option<Vec<String>>| {
        let mut names = names.iter().flatten();
        match names.find(|name| others.contains(name.as_str())) {
            Some(both) => Err(format!(
                "E_PACKAGE_NAMESPACE: {name} publishes {both} both as a namespace and in its default namespace"
            )),
            None => Ok(()),
        }
    };
    check(&published_names(&source))?;
    for file in package_files(package, module_bytes)? {
        if file.scope != scope || file.path == files[0] {
            continue;
        }
        let names = published_names(&file.source);
        check(&names)?;
        let needed = match names {
            Some(names) => names.iter().any(|name| used.contains(name.as_str())),
            None => !reading.contains(&file.path),
        };
        if needed {
            files.push(file.path);
        }
    }
    Ok(files)
}

/// `import module ns1.foo from pkg '@org.team.name'` names a published
/// namespace and a module in it; the other kinds work the same way. The default
/// namespace has no prefix (atto-spec 2026-12-31-module-import-visibility).
/// Returns the file, its namespace and the declaration's own name.
fn resolve_package_name(
    importer: &PackageRoot,
    packages: &HashMap<String, PackageRoot>,
    name: &str,
    (kind, full_name): (LinkedImportKind, &str),
    module_bytes: u64,
) -> Result<(PathBuf, String, String), String> {
    let package = dependency(importer, packages, name)?;
    let word = match kind {
        LinkedImportKind::Function => "fnc",
        LinkedImportKind::Type(keyword) => keyword,
        LinkedImportKind::Module | LinkedImportKind::Namespace => "module",
    };
    let mut files = None;
    let mut find = |namespace: &str, declared: &str| -> Result<Option<PathBuf>, String> {
        let Some(source) = package.namespaces.get(namespace) else {
            return Ok(None);
        };
        let target = package.directory.join(source);
        package.admit_source(&target)?;
        require_no_nested_manifest(&package.directory, &target)?;
        let source = load_module(&target, module_bytes)?;
        if declares(&source, kind, declared)? {
            return Ok(Some(target));
        }
        // The manifest names one file of the namespace; others may add to it.
        let (header, _) = declared_names(&source)?;
        let Some(scope) = namespace_of(package, &target, &header) else {
            return Ok(None);
        };
        let scope = scope_name(package, &scope);
        let files = match &mut files {
            Some(files) => files,
            none => none.insert(package_files(package, module_bytes)?),
        };
        for file in files.iter().filter(|file| file.scope == scope) {
            if declares(&file.source, kind, declared)? {
                return Ok(Some(file.path.clone()));
            }
        }
        Ok(None)
    };
    let mut found = None;
    // A module name may contain dots, so every split of the path is possible.
    let splits = full_name.match_indices('.').map(|(dot, _)| dot);
    let splits = splits.filter(|dot| word == "module" || !full_name[dot + 1..].contains('.'));
    for (namespace, module) in std::iter::once((DEFAULT_NAMESPACE, full_name))
        .chain(splits.map(|dot| (&full_name[..dot], &full_name[dot + 1..])))
    {
        if let Some(target) = find(namespace, module)? {
            let previous = found.replace((target, namespace.to_owned(), module.to_owned()));
            if let Some((_, first, _)) = previous {
                return Err(format!(
                    "E_DUPLICATE_MODULE: {name} defines {full_name} twice, in the namespaces {first} and {namespace}"
                ));
            }
        }
    }
    if let Some(found) = found {
        return Ok(found);
    }
    let mut namespaces: Vec<_> = package.namespaces.keys().collect();
    namespaces.sort();
    for namespace in namespaces {
        if namespace != DEFAULT_NAMESPACE && find(namespace, full_name)?.is_some() {
            return Err(format!(
                "E_PACKAGE_NAMESPACE: {name} has no {word} {full_name} in its default namespace; use {namespace}.{full_name}"
            ));
        }
    }
    Err(format!(
        "E_PACKAGE_NAMESPACE: {name} publishes no {word} {full_name}"
    ))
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
pub(crate) fn load_linked_units(
    entry_path: &Path,
    source: ImportHeader<'_>,
) -> Result<(String, Vec<LinkedUnit>), String> {
    let (body, units, _) = load_source_graph(entry_path, source, MAX_MODULE_BYTES, false, None)?;
    Ok((body, units))
}

pub(crate) fn load_nominal_linked_units(
    entry_path: &Path,
    source: ImportHeader<'_>,
) -> Result<(String, Vec<LinkedUnit>), String> {
    let max = MAX_NOMINAL_MODULE_BYTES;
    let (body, units, _) = load_source_graph(entry_path, source, max, false, None)?;
    Ok((body, units))
}

/// The files that a program was read from besides its own, each with the SHA-256
/// of what was read, or `None` when it could not be read.
pub(crate) type Reads = std::collections::BTreeMap<PathBuf, Option<String>>;

/// As the ordinary loaders, for the index: notes in `reads` what was read, also
/// when loading fails. With `siblings`, as `load_with_namespaces`.
pub(crate) fn load_for_index(
    entry_path: &Path,
    source: &str,
    siblings: bool,
    reads: &mut Reads,
) -> Result<WholeProgram, String> {
    let header = source_with_import_header(source)?;
    if header.is_none() && !siblings {
        return Ok(WholeProgram {
            body: source.to_owned(),
            units: Vec::new(),
            siblings: Vec::new(),
        });
    }
    let header = header.unwrap_or(ImportHeader {
        source: Cow::Borrowed(source),
        offsets: Vec::new(),
        reexports: Vec::new(),
    });
    let max = MAX_NOMINAL_MODULE_BYTES;
    let (body, units, siblings) =
        load_source_graph(entry_path, header, max, siblings, Some(reads))?;
    Ok(WholeProgram {
        body,
        units,
        siblings,
    })
}

/// A program with the files of its namespaces that no import names.
pub(crate) struct WholeProgram {
    pub(crate) body: String,
    pub(crate) units: Vec<LinkedUnit>,
    pub(crate) siblings: Vec<PathBuf>,
}

/// Loads a program together with the files that declare a name it uses, in the
/// namespace of the file that uses it (atto-spec
/// 2026-12-31-same-namespace-access). `None` when there is no such file.
///
/// For a program that does not compile by itself. So unrelated programs can be
/// in one folder, and a program that needs no other file never looks for one.
pub(crate) fn load_with_namespaces(
    entry_path: &Path,
    source: &str,
) -> Result<Option<WholeProgram>, String> {
    let header = source_with_import_header(source)?.unwrap_or(ImportHeader {
        source: Cow::Borrowed(source),
        offsets: Vec::new(),
        reexports: Vec::new(),
    });
    let (body, units, siblings) =
        load_source_graph(entry_path, header, MAX_NOMINAL_MODULE_BYTES, true, None)?;
    Ok((!siblings.is_empty()).then_some(WholeProgram {
        body,
        units,
        siblings,
    }))
}

fn load_source_graph(
    entry_path: &Path,
    source: ImportHeader<'_>,
    module_bytes: u64,
    whole_namespaces: bool,
    reads: Option<&mut Reads>,
) -> Result<(String, Vec<LinkedUnit>, Vec<PathBuf>), String> {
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
        Err(error)
            if error == "E_LINK_PACKAGE_ROOT_REQUIRED"
                && imports.iter().all(NamedImport::built_in) =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    let mut packages = HashMap::new();
    if let Some(root) = &root {
        root.admit_source(&entry)?;
        let mut cycles = Vec::new();
        collect_path_dependencies(root, &mut packages, &mut Vec::new(), &mut cycles)?;
        warn_of_cycles(cycles);
        // A package of a cycle may import the root like any other dependency.
        if packages
            .values()
            .any(|package| package.dependencies.contains_key(&root.name))
        {
            packages.insert(root.name.clone(), root.clone());
        }
    }
    let mut graph = SourceGraph {
        packages: &packages,
        visiting: HashSet::from([entry.clone()]),
        edges: HashSet::new(),
        expanded_edges: 0,
        modules: HashMap::new(),
        module_bytes,
        reads,
    };
    let scope = match &root {
        Some(root) => graph.admit_module_names(root, &entry, &body)?,
        None => None,
    };
    let mut units = graph.resolve(&entry, root.as_ref(), scope.as_deref(), (imports, &body), 0)?;
    let siblings = match &root {
        Some(root) if whole_namespaces => {
            graph.add_siblings(root, &entry, scope.as_deref(), &body, &mut units)?
        }
        _ => Vec::new(),
    };
    Ok((body, units, siblings))
}

/// A file that may add to a namespace.
struct Candidate {
    path: PathBuf,
    scope: String,
    source: String,
}

/// The files of a package that are in a shared namespace, in path order.
fn package_files(package: &PackageRoot, module_bytes: u64) -> Result<Vec<Candidate>, String> {
    let mut files = Vec::new();
    // Only the current manifest has folder namespaces.
    if !package.canonical {
        return Ok(files);
    }
    let mut folders = vec![package.directory.clone()];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        let unreadable = |error| format!("E_LINK_NAMESPACE_SCAN {}: {error}", folder.display());
        for entry in std::fs::read_dir(&folder).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            seen += 1;
            if seen > MAX_PACKAGE_ENTRIES {
                return Err(format!(
                    "E_LINK_NAMESPACE_SCAN: the package has more than {MAX_PACKAGE_ENTRIES} files and folders; import the file that declares the name"
                ));
            }
            // A link is not followed, like for an import.
            let kind = entry.file_type().map_err(unreadable)?;
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                // A folder with its own manifest is another package.
                if require_no_nested_manifest(&package.directory, &path.join("file")).is_ok() {
                    folders.push(path);
                }
                continue;
            }
            let atto = path
                .extension()
                .is_some_and(|extension| extension == "atto");
            if !kind.is_file() || !atto || package.admit_source(&path).is_err() {
                continue;
            }
            // A file that cannot be read or scanned cannot be imported either.
            let Ok(source) = load_module(&path, module_bytes) else {
                continue;
            };
            let Ok((header, _)) = declared_names(&source) else {
                continue;
            };
            if let Some(namespace) = namespace_of(package, &path, &header) {
                let scope = scope_name(package, &namespace);
                files.push(Candidate {
                    path,
                    scope,
                    source,
                });
            }
        }
    }
    files.sort_by(|first, second| first.path.cmp(&second.path));
    Ok(files)
}

/// Two files are in one package when its manifest is in the same folder.
fn package_name(package: &PackageRoot) -> String {
    package.directory.display().to_string()
}

fn scope_name(package: &PackageRoot, namespace: &str) -> String {
    format!("{}:{namespace}", package.directory.display())
}

/// The words that could be names of constants, as in `const int limit` and
/// `const limit: int`.
fn constants<'w>(words: &'w [&'w str]) -> impl Iterator<Item = &'w str> {
    let found = (0..words.len()).filter(|at| words[*at] == "const");
    found.flat_map(|at| words[at + 1..].iter().take(2).copied())
}

/// Whether `source` seems to declare one of the `used` names. Members count
/// too; the parser has the last word.
fn mentions_declaration(source: &str, used: &HashSet<String>) -> bool {
    words(source).is_ok_and(|words| {
        constants(&words).any(|name| used.contains(name))
            || words.windows(2).any(|pair| {
                matches!(
                    pair[0],
                    "fnc"
                        | "routine"
                        | "class"
                        | "struct"
                        | "interface"
                        | "enum"
                        | "actor"
                        | "type"
                        | "module"
                ) && used.contains(pair[1].split('.').next().unwrap_or(pair[1]))
            })
    })
}

/// A file of a loaded graph.
struct Loaded {
    path: PathBuf,
    scope: Option<String>,
    source: String,
    /// Loaded only because another file publishes names of it, or for an import
    /// of its namespace. The program may still need it for its own namespace.
    published: bool,
}

/// The files of a loaded graph, each with its namespace and its source.
fn loaded_files(units: &[LinkedUnit], published: bool, files: &mut Vec<Loaded>) {
    for unit in units {
        let published = published
            || ["$export", "$part"]
                .iter()
                .any(|prefix| unit.local_name.starts_with(prefix));
        if let Some(path) = &unit.source_identity {
            files.push(Loaded {
                path: path.clone(),
                scope: unit.scope.clone(),
                source: unit.source.clone(),
                published,
            });
        }
        loaded_files(&unit.imports, published, files);
    }
}

struct SourceGraph<'a> {
    packages: &'a HashMap<String, PackageRoot>,
    visiting: HashSet<PathBuf>,
    edges: HashSet<(PathBuf, String)>,
    expanded_edges: usize,
    /// The file that defines each full module name of a package.
    modules: HashMap<(PathBuf, String), PathBuf>,
    module_bytes: u64,
    reads: Option<&'a mut Reads>,
}

impl SourceGraph<'_> {
    fn note_read(&mut self, path: &Path, source: Option<&str>) {
        if let Some(reads) = &mut self.reads {
            let hash = source.map(|text| orescranelift::sha256::hex_digest(text.as_bytes()));
            reads.insert(path.to_path_buf(), hash);
        }
    }
    /// A namespace holds at most one module of a given name, whichever files of
    /// the package add to it. Returns the namespace, named with its package.
    fn admit_module_names(
        &mut self,
        package: &PackageRoot,
        path: &Path,
        source: &str,
    ) -> Result<Option<String>, String> {
        let (header, modules) = declared_names(source)?;
        let Some(namespace) = namespace_of(package, path, &header) else {
            return Ok(None);
        };
        let scope = scope_name(package, &namespace);
        let prefix = if namespace.is_empty() {
            namespace
        } else {
            namespace + "."
        };
        for module in modules {
            let name = format!("{prefix}{module}");
            let key = (package.directory.clone(), name);
            if let Some(first) = self.modules.get(&key) {
                if first != path {
                    return Err(format!(
                        "E_DUPLICATE_MODULE: {} is defined in {} and {}",
                        key.1,
                        first.display(),
                        path.display()
                    ));
                }
            } else {
                self.modules.insert(key, path.to_path_buf());
            }
        }
        Ok(Some(scope))
    }

    /// Adds the files whose declarations the program uses without an import, and
    /// the files that those need. Returns their paths.
    fn add_siblings(
        &mut self,
        root: &PackageRoot,
        entry: &Path,
        entry_scope: Option<&str>,
        body: &str,
        units: &mut Vec<LinkedUnit>,
    ) -> Result<Vec<PathBuf>, String> {
        let packages = self.packages;
        let mut files: HashMap<&Path, Vec<Candidate>> = HashMap::new();
        let mut pending = vec![Loaded {
            path: entry.to_path_buf(),
            scope: entry_scope.map(str::to_owned),
            source: body.to_owned(),
            published: false,
        }];
        loaded_files(units, false, &mut pending);
        let needed = pending.iter().filter(|file| !file.published);
        let mut loaded: HashSet<PathBuf> = needed.map(|file| file.path.clone()).collect();
        let mut added = Vec::new();
        while let Some(Loaded { scope, source, .. }) = pending.pop() {
            let Some(scope) = scope else { continue };
            let Some(package) = std::iter::once(root)
                .chain(packages.values())
                .find(|package| {
                    let directory = package.directory.display().to_string();
                    scope
                        .strip_prefix(&directory)
                        .is_some_and(|rest| rest.starts_with(':'))
                })
            else {
                continue;
            };
            let used: HashSet<String> = words(&source)?
                .into_iter()
                .filter_map(|word| word.split('.').next().map(str::to_owned))
                .collect();
            if !files.contains_key(package.directory.as_path()) {
                let found = package_files(package, self.module_bytes)?;
                files.insert(&package.directory, found);
            }
            for file in &files[package.directory.as_path()] {
                if file.scope != scope
                    || loaded.contains(&file.path)
                    || !mentions_declaration(&file.source, &used)
                {
                    continue;
                }
                let (header, _) = declared_names(&file.source)?;
                let (body, imports) = match source_with_import_header(&file.source)? {
                    Some(header) => split_entry(header)?,
                    None => (file.source.clone(), Vec::new()),
                };
                // A file that does not parse is loaded, which reports why.
                let names = crate::nominal_frontend::shared_names(&body);
                if names.is_ok_and(|names| !names.iter().any(|name| used.contains(name))) {
                    continue;
                }
                self.expanded_edges += 1;
                // No import can spell this name.
                let local_name = format!("$sibling{}", added.len());
                self.edges.insert((entry.to_owned(), local_name.clone()));
                if self.edges.len() > MAX_SOURCE_GRAPH_EDGES {
                    return Err("E_LINK_SOURCE_GRAPH_LIMIT".into());
                }
                self.note_read(&file.path, Some(&file.source));
                self.admit_module_names(package, &file.path, &file.source)?;
                self.visiting.insert(file.path.clone());
                let imports =
                    self.resolve(&file.path, Some(package), Some(&scope), (imports, &body), 1)?;
                self.visiting.remove(&file.path);
                let unit = LinkedUnit {
                    kind: LinkedImportKind::Namespace,
                    exported_name: match header {
                        Header::Named(name) => name,
                        _ => String::new(),
                    },
                    local_name,
                    expected_namespace: None,
                    compiler_owned: false,
                    source: body,
                    imports,
                    source_identity: Some(file.path.clone()),
                    scope: Some(scope.clone()),
                    importer_scope: entry_scope.map(str::to_owned),
                    package: Some(package_name(package)),
                    importer_package: Some(package_name(root)),
                };
                let mut new = Vec::new();
                loaded_files(std::slice::from_ref(&unit), false, &mut new);
                new.retain(|file: &Loaded| file.published || loaded.insert(file.path.clone()));
                pending.extend(new);
                added.push(file.path.clone());
                units.push(unit);
            }
        }
        Ok(added)
    }

    /// Loads a file of the shared library and the library files that it imports.
    fn shared_library_unit(
        &mut self,
        import: NamedImport,
        (name, source): (&'static str, &'static str),
        root: Option<&PackageRoot>,
        depth: usize,
    ) -> Result<LinkedUnit, String> {
        if self.module_bytes == MAX_MODULE_BYTES {
            return Err("E_LIBRARY_PROFILE_UNSUPPORTED: this library module requires typed nominal lowering".into());
        }
        // The same path for every importer, so that a class stays one type. No
        // file can have it, because it is not absolute.
        let path = PathBuf::from(format!("atto.{name}"));
        if !self.visiting.insert(path.clone()) {
            return Err("E_LINK_CYCLIC_IMPORT_UNSUPPORTED".into());
        }
        // A library file without a module may still be imported as one.
        let kind = match import.kind {
            LinkedImportKind::Module
                if !declares(source, LinkedImportKind::Module, &import.exported_name)? =>
            {
                LinkedImportKind::Namespace
            }
            kind => kind,
        };
        let (source, imports) = match source_with_import_header(source)? {
            Some(header) => split_entry(header)?,
            None => (source.to_owned(), Vec::new()),
        };
        let mut imports = self.resolve(&path, None, None, (imports, &source), depth + 1)?;
        self.visiting.remove(&path);
        if name == "std/env" {
            imports.push(LinkedUnit {
                kind: LinkedImportKind::Module,
                exported_name: "env".into(),
                local_name: "env".into(),
                expected_namespace: None,
                compiler_owned: true,
                source: include_str!("../stdlib/std/host_env.atto").into(),
                imports: Vec::new(),
                source_identity: None,
                scope: None,
                importer_scope: None,
                package: None,
                importer_package: Some("atto".into()),
            });
        }
        Ok(LinkedUnit {
            kind,
            exported_name: import.exported_name,
            local_name: import.local_name,
            expected_namespace: None,
            compiler_owned: false,
            source,
            imports,
            source_identity: Some(path),
            scope: None,
            importer_scope: None,
            package: Some("atto".into()),
            importer_package: Some(root.map_or_else(|| "atto".into(), package_name)),
        })
    }

    fn resolve(
        &mut self,
        entry: &Path,
        root: Option<&PackageRoot>,
        importer_scope: Option<&str>,
        (imports, body): (Vec<NamedImport>, &str),
        depth: usize,
    ) -> Result<Vec<LinkedUnit>, String> {
        if depth > MAX_SOURCE_GRAPH_DEPTH {
            return Err("E_LINK_SOURCE_GRAPH_DEPTH".into());
        }
        let mut units = Vec::with_capacity(imports.len());
        // The source and namespace of each file whose imports a unit already holds.
        let mut read = HashMap::new();
        for import in imports {
            self.expanded_edges += 1;
            self.edges
                .insert((entry.to_owned(), import.local_name.clone()));
            if self.edges.len() > MAX_SOURCE_GRAPH_EDGES
                || self.expanded_edges > MAX_EXPANDED_SOURCE_GRAPH_EDGES
            {
                return Err("E_LINK_SOURCE_GRAPH_LIMIT".into());
            }
            if self.module_bytes == MAX_MODULE_BYTES && import.local_name.starts_with("$export") {
                return Err("E_LINK_REEXPORT_UNSUPPORTED".into());
            }
            if let Some(text) = import.library_source {
                if self.module_bytes == MAX_MODULE_BYTES
                    && (import.specifier.contains("alloc/string")
                        || import.specifier.contains("std/json_text_object")
                        || import.specifier.ends_with("std/db/sqlite")
                        || import.specifier.ends_with("std/rx")
                        || import.specifier.ends_with("std/flow"))
                {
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
                    scope: None,
                    importer_scope: None,
                    package: None,
                    importer_package: root.map(package_name),
                });
                continue;
            }
            if let Some(unit) = import.shared_unit {
                units.push(self.shared_library_unit(import, unit, root, depth)?);
                continue;
            }
            let scalar = self.module_bytes == MAX_MODULE_BYTES;
            if scalar && import.package && import.kind != LinkedImportKind::Module {
                return Err("E_LINK_PACKAGE_SELECTOR_UNSUPPORTED".into());
            }
            let root = root.ok_or("E_LINK_PACKAGE_ROOT_REQUIRED")?;
            let importer = Importer {
                package: root,
                scope: importer_scope,
                depth,
            };
            if import.package && import.kind == LinkedImportKind::Namespace {
                let packages = self.packages;
                let owner = dependency(root, packages, &import.specifier)?;
                let used = names_used_through(&import.local_name, body)?;
                let names = &import.exported_name;
                let files =
                    namespace_files(owner, names, &used, &self.visiting, self.module_bytes)?;
                let mut parts = Vec::with_capacity(files.len());
                for (at, path) in files.into_iter().enumerate() {
                    self.expanded_edges += 1;
                    // No import can spell this name.
                    let local = format!("$part{at}");
                    let edge = format!("{}{local}", import.local_name);
                    self.edges.insert((entry.to_owned(), edge));
                    if self.edges.len() > MAX_SOURCE_GRAPH_EDGES {
                        return Err("E_LINK_SOURCE_GRAPH_LIMIT".into());
                    }
                    let key = (at == 0).then(|| names.clone());
                    let names = (import.kind, names.clone(), local);
                    parts.push(self.file((path, key, owner), names, importer, &mut read)?);
                }
                units.push(LinkedUnit {
                    kind: import.kind,
                    exported_name: import.exported_name,
                    local_name: import.local_name,
                    expected_namespace: None,
                    compiler_owned: false,
                    source: String::new(),
                    imports: parts,
                    source_identity: None,
                    scope: None,
                    importer_scope: importer_scope.map(str::to_owned),
                    package: Some(package_name(owner)),
                    importer_package: Some(package_name(root)),
                });
                continue;
            }
            let mut exported_name = import.exported_name;
            let (path, namespace, owner) = if import.package {
                let name = import
                    .specifier
                    .split_once('/')
                    .map_or(import.specifier.as_str(), |(name, _)| name);
                let (path, namespace) = if name == import.specifier {
                    let (path, namespace, module) = resolve_package_name(
                        root,
                        self.packages,
                        name,
                        (import.kind, &exported_name),
                        self.module_bytes,
                    )?;
                    exported_name = module;
                    (path, namespace)
                } else {
                    resolve_package_export(root, self.packages, &import.specifier)?
                };
                let owner = self.packages.get(name).ok_or("E_PACKAGE_MISSING")?;
                (path, Some(namespace), owner)
            } else {
                (resolve_import(entry, root, &import.specifier)?, None, root)
            };
            let names = (import.kind, exported_name, import.local_name);
            units.push(self.file((path, namespace, owner), names, importer, &mut read)?);
        }
        Ok(units)
    }

    /// Reads one imported file and what it imports. `key` is the namespace that
    /// the manifest publishes the file as.
    fn file(
        &mut self,
        (path, key, owner): (PathBuf, Option<String>, &PackageRoot),
        (kind, exported_name, local_name): (LinkedImportKind, String, String),
        importer: Importer<'_>,
        read: &mut HashMap<PathBuf, (String, Option<String>)>,
    ) -> Result<LinkedUnit, String> {
        let scalar = self.module_bytes == MAX_MODULE_BYTES;
        // Another name of a file that this file already imports from. The typed
        // graph reads the imports of a file once.
        let known = read.get(&path).filter(|_| !scalar).cloned();
        let (source, scope, imports, expected_namespace) = if let Some((source, scope)) = known {
            let namespace = key
                .map(|key| published_header(owner, &path, &source, key))
                .transpose()?;
            (source, scope, Vec::new(), namespace)
        } else {
            // The scalar graph has no staged initializer SCC lowering. Detect
            // cycles using the resolved file identity, before reading a peer.
            if !self.visiting.insert(path.clone()) {
                return Err("E_LINK_CYCLIC_IMPORT_UNSUPPORTED".into());
            }
            let source = load_bounded(&path, self.module_bytes);
            self.note_read(&path, source.as_deref().ok());
            let source = source?;
            let source = match offered(&source) {
                Ok(other) => other.unwrap_or(source),
                Err(error) => return Err(format!("{}: {error}", path.display())),
            };
            let scope = self.admit_module_names(owner, &path, &source)?;
            let namespace = key
                .map(|key| published_header(owner, &path, &source, key))
                .transpose()?;
            let (source, imports) = match source_with_import_header(&source)? {
                Some(header) => split_entry(header)?,
                None => (source, Vec::new()),
            };
            let depth = importer.depth + 1;
            let imports = (imports, source.as_str());
            let imports = self.resolve(&path, Some(owner), scope.as_deref(), imports, depth)?;
            self.visiting.remove(&path);
            read.insert(path.clone(), (source.clone(), scope.clone()));
            (source, scope, imports, namespace)
        };
        Ok(LinkedUnit {
            kind,
            exported_name,
            local_name,
            expected_namespace,
            compiler_owned: false,
            source,
            imports,
            source_identity: Some(path),
            scope,
            importer_scope: importer.scope.map(str::to_owned),
            package: Some(package_name(owner)),
            importer_package: Some(package_name(importer.package)),
        })
    }
}

/// The file that an import is in.
#[derive(Clone, Copy)]
struct Importer<'a> {
    package: &'a PackageRoot,
    scope: Option<&'a str>,
    depth: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_namespace_import_uses_the_names_behind_its_alias() {
        for (alias, source, expected) in [
            ("app", "return app.inc(n);", vec!["inc"]),
            ("app", "new app.Dot(app.sums.add(1))", vec!["Dot", "sums"]),
            ("app", "app\n  /* x */ . inc", vec!["inc"]),
            ("app", "`http://é ${app.inc(1)}`", vec!["inc"]),
            ("app", "(app).inc + ((app)).dec", vec!["inc", "dec"]),
            ("app", "f(app).inc; (my.app).inc", vec!["inc"]),
            ("app", "// app.inc\n/* app.inc */ inc; n.inc()", vec![]),
            ("app", "\"see app.inc\" + 'app.inc'; \"app\".inc", vec![]),
            ("app", "my.app.inc; myapp.inc; app; x.inc; 1.app", vec![]),
            (
                "net.http",
                "net.http.two(net . http.one)",
                vec!["two", "one"],
            ),
            ("net.http", "net.two; http.two; my.net.http.two", vec![]),
        ] {
            let names = names_used_through(alias, source).unwrap();
            assert_eq!(names, expected.into_iter().collect(), "{source}");
        }
    }

    #[test]
    fn hosted_http_namespace_alias_resolves_verified_unit() {
        for spelling in [
            "import namespace http as client from std.http;",
            "import ns http as client from std.http;",
            "import http as client from std.http;",
        ] {
            let import = parse_import_line(spelling).expect("canonical namespace alias");
            assert_eq!(import.exported_name, "http");
            assert_eq!(import.local_name, "client");
            assert_eq!(import.specifier, "atto.std/http");
            assert!(import.shared_unit.is_some());
        }
        assert!(parse_import_line("import namespace fs as client from std.http;").is_err());
        assert!(parse_import_line("import namespace client from std.http;").is_err());
        assert!(parse_import_line("import namespace client from std.unregistered;").is_err());
    }
    #[test]
    fn library_names_have_dots() {
        for (spelling, specifier) in [
            ("import module log from std.log;", "atto.std/log"),
            ("import module log from \"std.log\";", "atto.std/log"),
            ("import fnc max from core.num;", "atto.core/num"),
            (
                "import module tcp_policy from core.net.tcp_policy;",
                "atto.core/net/tcp_policy",
            ),
            ("import class Deque from alloc.deque;", "atto.alloc/deque"),
        ] {
            let import = parse_import_line(spelling).expect(spelling);
            assert_eq!(import.specifier, specifier);
            assert!(import.shared_unit.is_some(), "{spelling}");
        }
        for refused in [
            "import module nope from std.nope;",
            "import module nope from \"std.nope\";",
            "import module num from core..num;",
            "import module num from core.num.;",
            "import module num from core;",
            "import module num from other.num;",
            "import module num from ores.core.num;",
        ] {
            assert!(parse_import_line(refused).is_err(), "{refused}");
        }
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
