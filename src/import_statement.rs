//! Import statements with several names (atto-spec static-imports-v2, 2.1).
//!
//! `import class (C, D), fnc f from "./x.atto";` is read as one import for each
//! name, so every name follows the rules of a single import.

use crate::frontend::{line_break_width, quoted_source::scan_quoted};

/// The import statement at `start`, with one space for each run of blanks and
/// comments, and the offset after its semicolon.
pub(super) fn read(source: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = source.as_bytes();
    let mut text = String::new();
    let mut at = start;
    while at < bytes.len() {
        let end = if bytes[at..].starts_with(b"//") {
            let mut end = at;
            while end < bytes.len() && line_break_width(bytes, end) == 0 {
                end += 1;
            }
            at = end;
            continue;
        } else if matches!(bytes[at], b'\'' | b'"' | b'`') {
            scan_quoted(source, at)?
        } else {
            let width = source[at..].chars().next().map_or(1, char::len_utf8);
            at + width
        };
        let token = &source[at..end];
        if token.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
            if !text.ends_with(' ') {
                text.push(' ');
            }
        } else {
            text.push_str(token);
        }
        at = end;
        if token == ";" {
            return Ok((text, at));
        }
    }
    Err("E_LINK_IMPORT_SYNTAX: an import ends with a semicolon".into())
}

/// One statement for each name that `statement` binds.
pub(super) fn split(statement: &str) -> Result<Vec<String>, String> {
    let imports = names(statement)?;
    Ok(imports.into_iter().flat_map(library_names).collect())
}

/// The names that an import of a whole library file binds (atto-spec
/// static-imports-v2, 2.3). `import std.future;` and `import future from
/// std.future;` bind `future` and `std.future`, `import namespace std.future;`
/// binds the full name only, and an alias is the only name. `import * as f from
/// std.future;` is another spelling of the alias. Any other import stays as it is.
fn library_names(import: String) -> Vec<String> {
    let parts = || {
        let clause = import.strip_prefix("import ")?.strip_suffix(';')?.trim();
        let (selected, source) = match clause.rsplit_once(" from ") {
            Some((selected, source)) => (selected, Some(source.trim())),
            None => (clause, None),
        };
        let bare = ["namespace ", "ns "]
            .iter()
            .find_map(|kind| selected.strip_prefix(kind));
        let (name, alias) = match bare.unwrap_or(selected).split_once(" as ") {
            Some((name, alias)) => (name, Some(alias)),
            None => (bare.unwrap_or(selected), None),
        };
        let full = match source {
            Some(source) => ['"', '\'']
                .iter()
                .find_map(|quote| source.strip_prefix(*quote)?.strip_suffix(*quote))
                .unwrap_or(source),
            None => name,
        };
        super::library_path(full)?;
        let unit = full.rsplit('.').next()?;
        let all = name == "*" && alias.is_some() && bare.is_none() && source.is_some();
        if name != unit && name != full && !all {
            return None;
        }
        let bound = match alias {
            Some(alias) => vec![alias],
            None if name == unit || source.is_none() && bare.is_none() => vec![unit, full],
            None => vec![full],
        };
        let import = |name| format!("import {unit} as {name} from {full};");
        Some(bound.into_iter().map(import).collect())
    };
    parts().unwrap_or_else(|| vec![import.clone()])
}

fn names(statement: &str) -> Result<Vec<String>, String> {
    let quote = statement.find(['"', '\'']).unwrap_or(statement.len());
    let selection = statement[..quote]
        .rfind(" from ")
        .map(|from| &statement[..from]);
    let Some(selection) = selection.filter(|text| text.contains([',', '(', '['])) else {
        return Ok(vec![statement.to_owned()]);
    };
    let source = &statement[selection.len()..];
    let list = selection
        .strip_prefix("import ")
        .ok_or("E_LINK_IMPORT_SYNTAX")?;
    let mut imports = Vec::new();
    for (kind, name) in names_of(&tokens(list))? {
        let kind = kind.map(|kind| format!("{kind} ")).unwrap_or_default();
        imports.push(format!("import {kind}{name}{source}"));
    }
    Ok(imports)
}

fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    for word in text.split(' ') {
        let mut rest = word;
        while let Some(at) = rest.find([',', '(', ')', '[', ']']) {
            tokens.extend([&rest[..at], &rest[at..=at]]);
            rest = &rest[at + 1..];
        }
        tokens.push(rest);
    }
    tokens.retain(|token| !token.is_empty());
    tokens
}

type Name<'a> = (Option<&'a str>, String);

fn names_of<'a>(tokens: &[&'a str]) -> Result<Vec<Name<'a>>, String> {
    // One group is the whole list, or the list has delimiters of its own.
    if let Some(inner) = delimited(tokens)?
        && let Err(_) | Ok([]) = group(inner).as_deref()
    {
        let inner = inner.strip_suffix(&[","]).unwrap_or(inner);
        return items(inner)?.into_iter().map(item).flat_map(flat).collect();
    }
    let items = items(tokens)?;
    let (first, rest) = items.split_first().ok_or(SYNTAX)?;
    // `class C, D as E`: the names after the first have its kind.
    if delimited(first)?.is_none() && !first.contains(&"(") && !first.contains(&"[") {
        let (kind, _) = kind_and_name(first)?;
        if let Some(names) = rest
            .iter()
            .map(|name| plain(name))
            .collect::<Option<Vec<_>>>()
        {
            let first = plain(&first[usize::from(kind.is_some())..]).ok_or(SYNTAX)?;
            let names = std::iter::once(first).chain(names);
            return Ok(names.map(|name| (kind, name)).collect());
        }
    }
    items.into_iter().map(item).flat_map(flat).collect()
}

const SYNTAX: &str = "E_LINK_IMPORT_SYNTAX: each part of this import list needs a kind, such as `class C` or `class (C, D)`";

fn flat<T>(result: Result<Vec<T>, String>) -> Vec<Result<T, String>> {
    match result {
        Ok(found) => found.into_iter().map(Ok).collect(),
        Err(error) => vec![Err(error)],
    }
}

/// The tokens inside one pair of delimiters around all of `tokens`.
fn delimited<'t, 'a>(tokens: &'t [&'a str]) -> Result<Option<&'t [&'a str]>, String> {
    let mut open = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "(" => open.push(")"),
            "[" => open.push("]"),
            ")" | "]" => {
                if open.pop() != Some(*token) {
                    return Err("E_LINK_IMPORT_SYNTAX: mismatched delimiters".into());
                }
                if open.is_empty() && at + 1 < tokens.len() {
                    return Ok(None);
                }
            }
            _ if open.is_empty() => return Ok(None),
            _ => {}
        }
    }
    if !open.is_empty() || tokens.is_empty() {
        return Err("E_LINK_IMPORT_SYNTAX: mismatched delimiters".into());
    }
    Ok(Some(&tokens[1..tokens.len() - 1]))
}

/// Splits at the commas outside all delimiters.
fn items<'t, 'a>(tokens: &'t [&'a str]) -> Result<Vec<&'t [&'a str]>, String> {
    let mut depth = 0usize;
    let items: Vec<_> = tokens
        .split(|token| {
            match *token {
                "(" | "[" => depth += 1,
                ")" | "]" => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0 && *token == ","
        })
        .collect();
    if items.iter().any(|item| item.is_empty()) {
        return Err("E_LINK_IMPORT_SYNTAX: a name is missing beside a comma".into());
    }
    Ok(items)
}

/// `C` or `C as D`.
fn plain(tokens: &[&str]) -> Option<String> {
    let word = |token: &str| !matches!(token, "(" | ")" | "[" | "]" | "as");
    match tokens {
        [name] if word(name) => Some((*name).to_owned()),
        [name, "as", alias] if word(name) && word(alias) => Some(format!("{name} as {alias}")),
        _ => None,
    }
}

fn kind_and_name<'a>(tokens: &[&'a str]) -> Result<Name<'a>, String> {
    if let Some(name) = plain(tokens) {
        return Ok((None, name));
    }
    let (kind, name) = tokens.split_first().ok_or(SYNTAX)?;
    Ok((Some(kind), plain(name).ok_or(SYNTAX)?))
}

/// `class C, D`, the inside of a group.
fn group<'a>(tokens: &[&'a str]) -> Result<Vec<Name<'a>>, String> {
    let items = items(tokens)?;
    let (first, rest) = items.split_first().ok_or(SYNTAX)?;
    let (kind, first) = kind_and_name(first)?;
    let kind = Some(kind.ok_or(SYNTAX)?);
    let rest = rest.iter().map(|name| plain(name).ok_or(SYNTAX));
    let names: Vec<String> = std::iter::once(Ok(first))
        .chain(rest)
        .collect::<Result<_, _>>()?;
    Ok(names.into_iter().map(|name| (kind, name)).collect())
}

/// `class C`, `class (C, D)` or `(class C, D)`.
fn item<'a>(tokens: &[&'a str]) -> Result<Vec<Name<'a>>, String> {
    if let Some(inner) = delimited(tokens)? {
        return group(inner);
    }
    if let [kind, list @ ..] = tokens
        && let Ok(Some(inner)) = delimited(list)
    {
        let names = items(inner)?
            .into_iter()
            .map(|name| plain(name).ok_or(SYNTAX));
        return names
            .map(|name| Ok((Some(*kind), name?)))
            .collect::<Result<_, String>>();
    }
    match kind_and_name(tokens)? {
        (None, _) => Err(SYNTAX.into()),
        named => Ok(vec![named]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(selection: &str) -> Result<String, String> {
        let (text, _) = read(&format!("import {selection} from \"./x.atto\"; rest"), 0)?;
        let parts = split(&text)?;
        let strip = |part: &String| {
            let part = part.strip_prefix("import ").unwrap();
            part.strip_suffix(" from \"./x.atto\";").unwrap().to_owned()
        };
        Ok(parts.iter().map(strip).collect::<Vec<_>>().join("; "))
    }

    #[test]
    fn each_name_becomes_one_import() {
        for (selection, expected) in [
            ("class C", "class C"),
            ("f", "f"),
            ("f, g as h", "f; g as h"),
            ("class C, D as E", "class C; class D as E"),
            ("fnc f, g, h", "fnc f; fnc g; fnc h"),
            ("class C, fnc f, module a.b", "class C; fnc f; module a.b"),
            ("class C, fnc (f)", "class C; fnc f"),
            ("class (C, D), fnc [f, g]", "class C; class D; fnc f; fnc g"),
            ("(class C, D)", "class C; class D"),
            ("[class C]", "class C"),
            (
                "(class C, fnc f, (module x, y),)",
                "class C; fnc f; module x; module y",
            ),
            ("([class C, D], fnc [f])", "class C; class D; fnc f"),
            ("class C, // note\n\t D", "class C; class D"),
            // `type` is a function here.
            ("type, as_text", "type; as_text"),
        ] {
            assert_eq!(names(selection).as_deref(), Ok(expected), "{selection}");
        }
    }

    #[test]
    fn a_list_is_complete() {
        for selection in [
            "class C, D,",
            "class C,, D",
            ", class C",
            "class ()",
            "()",
            "(C, D)",
            "class (C, D",
            "class (C, D]",
            "class C, fnc f, g",
            "class (C, fnc f)",
            "class (C, D,)",
            "class ((C, D))",
            "((class C, fnc f))",
            "(class C, D,)",
            "class C as, D",
        ] {
            assert!(names(selection).is_err(), "{selection}");
        }
        assert!(read("import f from \"./x.atto\"", 0).is_err());
    }
}
