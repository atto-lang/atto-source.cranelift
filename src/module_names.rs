//! Dotted module names (atto-spec import-selectors-v1, sections 2 and 4).
//!
//! `define module foo.bar.baz as ... end` declares one flat logical name. It
//! is not nested in `foo.bar`, and no prefix has to exist. The parsers see each
//! such name as one identifier token, and a `{ ... }` module body as the
//! equivalent `as ... end` body.

use std::collections::HashSet;

/// Same limit as every other qualified name in the compiler.
pub(crate) const MAX_COMPONENTS: usize = 8;

/// The keyword table of atto-spec chapter 16. A reserved word may follow a dot
/// in a use, but never names a declaration (chapter 01).
const RESERVED: &str = "abstract actor arr as async await block break catch cb class conforms const continue \
    contract cpu def default defer define do done elif else elseif end eq extends false \
    fi finally fnc for from generator gpu if ifnot impl implements import interface is \
    isoactor let loop match matches module mut namespace nb neq new nlex null obj of \
    over panic private pub quantum raise readch recover return routine rt select self \
    shared spawn static struct super suspends switch then throw trait trap true try type \
    typeof types unless untrusted val void while writech yield";

pub(crate) fn reserved(name: &str) -> bool {
    RESERVED.split_whitespace().any(|word| word == name)
}

fn identifier(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

/// A module name in source text: one to eight identifiers joined by dots.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn valid(name: &str) -> bool {
    name.split('.').count() <= MAX_COMPONENTS && name.split('.').all(identifier)
}

fn components(tokens: &[String], at: usize) -> usize {
    if !tokens.get(at).is_some_and(|t| identifier(t)) {
        return 0;
    }
    let mut count = 1;
    while tokens.get(at + 2 * count - 1).is_some_and(|t| t == ".")
        && tokens.get(at + 2 * count).is_some_and(|t| identifier(t))
    {
        count += 1;
    }
    count
}

fn path(tokens: &[String], at: usize, count: usize) -> String {
    let parts: Vec<&str> = (0..count).map(|i| tokens[at + 2 * i].as_str()).collect();
    parts.join(".")
}

/// Index of a module's name when `at` is the `module` word of a declaration.
fn declared_name(tokens: &[String], at: usize) -> Option<usize> {
    let before = at.checked_sub(1).map(|i| tokens[i].as_str());
    let declares = match before {
        Some("define") => true,
        Some("pub") => at >= 2 && tokens[at - 2] == "define",
        _ => false,
    };
    (tokens[at] == "module" && declares).then_some(at + 1)
}

/// The dotted modules a file offers to its namespace.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn shared_dotted(tokens: &[String]) -> Vec<String> {
    let shared = |at: &usize| *at < 2 || tokens[at - 2] != "internal";
    (0..tokens.len())
        .filter_map(|at| {
            // `define module` or `define pub module`.
            let name = declared_name(tokens, at)?;
            let define = tokens[..at].iter().rposition(|token| token == "define")? + 1;
            let count = components(tokens, name);
            (count > 1 && shared(&define)).then(|| path(tokens, name, count))
        })
        .collect()
}

/// Rewrites one file's tokens. `imported` holds the module names its import
/// lines bind; those lines are gone from the token list. A file without a
/// dotted name or a braced module keeps its exact tokens.
pub(crate) fn normalize<'a>(
    mut tokens: Vec<String>,
    imported: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<String>, String> {
    let mut dotted = HashSet::new();
    let mut single = HashSet::new();
    for name in imported {
        let names = if name.contains('.') {
            &mut dotted
        } else {
            &mut single
        };
        names.insert(name.to_owned());
    }
    let mut heads = HashSet::new();
    let mut braces = Vec::new();
    for at in 0..tokens.len() {
        let Some(name) = declared_name(&tokens, at) else {
            continue;
        };
        let count = components(&tokens, name);
        if count == 0 {
            continue;
        }
        if count > MAX_COMPONENTS {
            return Err("E_MODULE_NAME_LIMIT: a module name has at most 8 components".into());
        }
        let mut parts = (0..count).map(|i| tokens[name + 2 * i].as_str());
        if let Some(word) = parts.find(|part| reserved(part)) {
            return Err(format!(
                "E_RESERVED: '{word}' is a reserved word and cannot be used in a module name"
            ));
        }
        let names = if count > 1 { &mut dotted } else { &mut single };
        names.insert(path(&tokens, name, count));
        heads.insert(name);
        braces.push(name + 2 * count - 1);
    }
    // Only a matched pair becomes `as ... end`; the parser reports the rest.
    for open in braces {
        if tokens.get(open).is_some_and(|t| t == "{")
            && let Some(close) = closing_brace(&tokens, open)
        {
            tokens[open] = "as".into();
            tokens[close] = "end".into();
        }
    }
    if dotted.is_empty() {
        return Ok(tokens);
    }
    join(tokens, &dotted, &single, &heads)
}

fn closing_brace(tokens: &[String], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match token.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn join(
    tokens: Vec<String>,
    dotted: &HashSet<String>,
    single: &HashSet<String>,
    heads: &HashSet<usize>,
) -> Result<Vec<String>, String> {
    let mut joined = Vec::with_capacity(tokens.len());
    let mut scopes = Scopes::default();
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens[at].as_str();
        let next = tokens.get(at + 1).map_or("", String::as_str);
        scopes.enter(token, next)?;
        let mut count = 1;
        if heads.contains(&at) {
            count = components(&tokens, at);
        } else if identifier(token) && (at == 0 || tokens[at - 1] != ".") {
            // The longest known path that qualifies a member.
            count = (2..=components(&tokens, at).min(MAX_COMPONENTS))
                .rev()
                .find(|count| {
                    tokens.get(at + 2 * count - 1).is_some_and(|t| t == ".")
                        && dotted.contains(&path(&tokens, at, *count))
                })
                .unwrap_or(1);
            if count > 1 {
                scopes.used.insert(token);
            } else if next != "(" && !(next == "." && single.contains(token)) {
                // A call and a one-component module qualifier declare nothing.
                scopes.name(token);
            }
        }
        joined.push(path(&tokens, at, count));
        at += 2 * count - 1;
    }
    scopes.finish_class()?;
    Ok(joined)
}

/// The names that could also own a dotted path: the parameters and locals of
/// one callable, and the fields of the class around it. Methods need no
/// keyword, so inside a class a callable also ends where its body closes.
#[derive(Default)]
struct Scopes<'a> {
    used: HashSet<&'a str>,
    names: HashSet<&'a str>,
    depth: usize,
    parens: usize,
    class_header: bool,
    class: Option<Class<'a>>,
}

#[derive(Default)]
struct Class<'a> {
    /// Brace depth of the class members.
    depth: usize,
    used: HashSet<&'a str>,
    fields: HashSet<&'a str>,
}

impl<'a> Scopes<'a> {
    fn enter(&mut self, token: &'a str, next: &str) -> Result<(), String> {
        match token {
            "define" => self.finish_class()?,
            "class" | "actor" | "struct" if identifier(next) => {
                self.finish_class()?;
                self.class_header = true;
            }
            "as" if self.class_header => self.open_class(),
            "fnc" | "routine" | "mtd" if identifier(next) => self.finish()?,
            "pub" | "private" if self.class.is_some() => self.finish()?,
            "end" if self.member_level() => self.finish_class()?,
            "(" | "[" => self.parens += 1,
            ")" | "]" => self.parens = self.parens.saturating_sub(1),
            "{" => {
                self.depth += 1;
                if self.class_header {
                    self.open_class();
                }
            }
            "}" => {
                self.depth = self.depth.saturating_sub(1);
                if self.class.as_ref().is_some_and(|c| self.depth < c.depth) {
                    self.finish_class()?;
                } else if self.member_level() {
                    self.finish()?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn open_class(&mut self) {
        self.class_header = false;
        self.class = Some(Class {
            depth: self.depth,
            ..Class::default()
        });
    }

    fn member_level(&self) -> bool {
        let depth = self.depth;
        self.parens == 0 && self.class.as_ref().is_some_and(|c| c.depth == depth)
    }

    fn name(&mut self, name: &'a str) {
        if self.member_level()
            && let Some(class) = &mut self.class
        {
            class.fields.insert(name);
        } else {
            self.names.insert(name);
        }
    }

    /// Ends one callable. Its paths still count against the class's fields.
    fn finish(&mut self) -> Result<(), String> {
        reject_ambiguous(&self.used, &self.names)?;
        self.names.clear();
        if let Some(class) = &mut self.class {
            class.used.extend(&self.used);
        }
        self.used.clear();
        Ok(())
    }

    fn finish_class(&mut self) -> Result<(), String> {
        self.finish()?;
        self.class_header = false;
        match self.class.take() {
            Some(class) => reject_ambiguous(&class.used, &class.fields),
            None => Ok(()),
        }
    }
}

/// A local, parameter or field named like the first component of a used path
/// could also own the path. Neither reading may win silently.
fn reject_ambiguous(used: &HashSet<&str>, names: &HashSet<&str>) -> Result<(), String> {
    match used.iter().filter(|root| names.contains(*root)).min() {
        Some(root) => Err(format!(
            "E_MODULE_PATH_AMBIGUOUS: '{root}' starts a dotted module name and is also a name in this scope; rename it or import the module with 'as'"
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(source: &str) -> Vec<String> {
        source.split_whitespace().map(str::to_owned).collect()
    }
    fn run(source: &str, imported: &[&str]) -> Result<String, String> {
        normalize(words(source), imported.iter().copied()).map(|tokens| tokens.join(" "))
    }

    #[test]
    fn both_body_forms_read_the_same() {
        let expected = "define pub module a.b.c as fnc f ( ) { g { } } end <eof>";
        for source in [
            "define pub module a . b . c as fnc f ( ) { g { } } end <eof>",
            "define pub module a . b . c { fnc f ( ) { g { } } } <eof>",
        ] {
            assert_eq!(run(source, &[]).unwrap(), expected);
        }
    }

    #[test]
    fn the_longest_bound_path_owns_the_member() {
        assert_eq!(
            run(
                "a . b . c . f ( a . b . g , a . h , x . a . b . f )",
                &["a.b", "a.b.c", "a"]
            )
            .unwrap(),
            "a.b.c . f ( a.b . g , a . h , x . a . b . f )"
        );
    }

    #[test]
    fn files_without_dotted_modules_keep_their_tokens() {
        let source = "define module a as fnc f ( ) { return a . b . c ; } end";
        assert_eq!(run(source, &["b"]).unwrap(), source);
    }

    #[test]
    fn reserved_words_never_name_a_module() {
        for name in ["class", "foo . class", "match . foo", "foo . unless . bar"] {
            for (open, close) in [("as", "end"), ("{", "}")] {
                let source = format!("define module {name} {open} fnc f ( ) {{ }} {close}");
                let error = run(&source, &[]).unwrap_err();
                assert!(error.starts_with("E_RESERVED"), "{source}");
            }
        }
        let source = "define module foo . sync as fnc f ( ) { } end";
        assert!(run(source, &[]).is_ok());
        // A use may still name a member with a reserved word.
        assert!(run("a . b . match ( )", &["a.b"]).is_ok());
    }

    #[test]
    fn a_shadowed_first_component_is_rejected_per_function() {
        let shared = "fnc f ( int a ) { return a ; }";
        assert!(
            run(
                &format!("{shared} fnc g ( ) {{ return a . b . h ( ) ; }}"),
                &["a.b"]
            )
            .is_ok()
        );
        let error = run("fnc f ( int a ) { return a . b . h ( a ) ; }", &["a.b"]).unwrap_err();
        assert!(error.starts_with("E_MODULE_PATH_AMBIGUOUS"));
    }

    #[test]
    fn a_name_counts_only_in_its_own_callable() {
        // Methods need no keyword, and the classes and functions end in between.
        for source in [
            "class C as pub f ( int a ) { return a ; } pub g ( ) { return a . b . h ( ) ; } end",
            "class C as f ( int a ) { return a ; } g ( ) { return a . b . h ( ) ; } end",
            "class C { f ( int a ) { return a ; } g ( ) { return a . b . h ( ) ; } }",
            "class C as let int a = 1 ; end fnc g ( ) { return a . b . h ( ) ; }",
            "class C { let int a ; } fnc g ( ) { return a . b . h ( ) ; }",
            "fnc a ( ) { return 1 ; } fnc g ( ) { return a ( ) + a . b . h ( ) ; }",
        ] {
            let joined = run(source, &["a.b"]).unwrap();
            assert!(joined.contains("a.b . h"), "{joined}");
        }
    }

    #[test]
    fn a_field_or_a_name_shared_with_a_short_module_is_ambiguous() {
        for source in [
            "class C as let int a = 1 ; pub fnc g ( ) { return a . b . h ( ) ; } end",
            "class C as let int a = 1 ; g ( ) { return a . b . h ( ) ; } end",
            "class C { g ( ) { return a . b . h ( ) ; } let int a ; }",
            "class C as f ( ) { return 1 ; } g ( int a ) { return a . b . h ( ) ; } end",
            "fnc g ( ) { val int a = 1 ; return a . b . h ( ) + a ; }",
        ] {
            let error = run(source, &["a", "a.b"]).unwrap_err();
            assert!(error.starts_with("E_MODULE_PATH_AMBIGUOUS"), "{error}");
        }
        assert!(
            run(
                "fnc g ( ) { return a . f ( ) + a . b . h ( ) ; }",
                &["a", "a.b"]
            )
            .is_ok()
        );
    }

    #[test]
    fn names_have_at_most_eight_components() {
        assert!(run("define module a . b . c . d . e . f . g . h as end", &[]).is_ok());
        assert!(
            run(
                "define module a . b . c . d . e . f . g . h . i as end",
                &[]
            )
            .is_err()
        );
        assert!(valid("a.b.c.d.e.f.g.h") && !valid("a.b.c.d.e.f.g.h.i"));
        assert!(!valid("a..b") && !valid(".a") && !valid("a.") && !valid("a.1"));
    }
}
