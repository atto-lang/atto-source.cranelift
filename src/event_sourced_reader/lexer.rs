//! UTF-8 lexer for the browser AttoLang subset.
//!
//! Follows spec chapter 16 lexical rules: case-sensitive identifiers that start
//! with a letter or `_`, `//` line comments, nesting `/* */` block comments,
//! decimal integers with `_` separators, `"..."`/`'...'` strings.
//! Floats, imaginary literals, templates and Symbols are recognised so that
//! they can be rejected with a precise diagnostic instead of a generic error.

use super::diag::{Diagnostic, Pos};
use super::primitive_spelling::canonical_after;

// Generated subset of atto-common-source diagnostics.rs
const E_BANG_KEYWORD_WHITESPACE: &str = "E_BANG_KEYWORD_WHITESPACE";
const E_REMOVED_RT_FAIL: &str = "E_REMOVED_RT_FAIL";


#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Ident(String),
    /// Decimal integer literal. `None` means it exceeds 2^63 (only valid
    /// directly after unary minus as `-9223372036854775808`).
    Int(Option<u64>),
    /// Float literal, stored as `f64::to_bits` so `Tok` stays `Eq`.
    Float(u64),
    Str(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Colon,
    ColonColon,
    Arrow,
    /// Exact U+2022 BULLET for return-first callable declarations.
    Bullet,
    Dot,
    Assign,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    PlusPlus,
    PlusAssign,
    Minus,
    MinusMinus,
    Star,
    /// Contiguous `yield*` delegation token; whitespace makes it two tokens.
    YieldStar,
    Slash,
    Bang,
    UnicodeNot,
    Question,
    Pipe,
    PipeGt,
    /// Reverse functional application, distinct from '<' and '|'.
    PipeLt,
    Amp,
    /// Contextual return alias at the beginning of a statement.
    Caret,
    At,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
}

pub const MAX_TOKENS: usize = 32_768;
pub const MAX_STRING_BYTES: usize = 4_096;

// Match the Java reference's CR, LF and CRLF source position semantics.
pub(crate) fn advance_source_position(c: char, previous_cr: &mut bool, line: &mut u32, col: &mut u32) {
    match c {
        '\r' => { *line += 1; *col = 1; }
        '\n' if *previous_cr => {}
        '\n' => { *line += 1; *col = 1; }
        _ => { *col += 1; }
    }
    *previous_cr = c == '\r';
}

pub fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    lex_profile(source, false)
}

pub(crate) fn lex_regex_guest(source: &str) -> Result<Vec<Token>, Diagnostic> {
    lex_profile(source, true)
}

fn lex_profile(source: &str, regex_guest: bool) -> Result<Vec<Token>, Diagnostic> {
    // Scan raw source before comments or quoted literals can hide controls.
    let (mut raw_line, mut raw_col) = (1u32, 1u32);
    let mut raw_previous_cr = false;
    for c in source.chars() {
        if matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            return Err(Diagnostic::new(Pos { line: raw_line, col: raw_col },
                "E_SOURCE_BIDI", "bidirectional Unicode control in source"));
        }
        advance_source_position(c, &mut raw_previous_cr, &mut raw_line, &mut raw_col);
    }
    let chars: Vec<char> = source.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    let mut previous_cr = false;
    macro_rules! bump {
        () => {{
            advance_source_position(chars[i], &mut previous_cr, &mut line, &mut col);
            i += 1;
        }};
    }
    while i < chars.len() {
        let c = chars[i];
        let pos = Pos { line, col };
        if c == '\0' {
            return Err(Diagnostic::new(pos, "E_NUL", "NUL characters are not allowed in source"));
        }
        if matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{b}' | '\u{c}') {
            bump!();
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && !matches!(chars[i], '\r' | '\n') {
                bump!();
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let mut depth = 0usize;
            loop {
                if i >= chars.len() {
                    return Err(Diagnostic::new(pos, "E_COMMENT", "unterminated block comment"));
                }
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    bump!();
                    bump!();
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    bump!();
                    bump!();
                    if depth == 0 {
                        break;
                    }
                } else {
                    bump!();
                }
            }
            continue;
        }
        let regex_guest = regex_guest && matches!(out.get(0..2),
            Some([Token {tok: Tok::Ident(a), ..}, Token {tok: Tok::Ident(b), ..}])
            if a == "const" && (b == "Regex" || b == "Pattern"));
        if out.len() >= MAX_TOKENS {
            return Err(Diagnostic::new(pos, "E_SOURCE_LIMIT", "too many tokens"));
        }
        // Only this closed profile admits one decimal identifier hole.
        // The internal marker cannot be produced by the identifier scanner.
        if regex_guest && chars[i..].starts_with(&['@', '|', '$', '{']) {
            let mut end = i + 4;
            while chars.get(end).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                end += 1;
            }
            if end > i + 4 && chars[end..].starts_with(&['}', '|']) {
                let id: String = chars[i+4..end].iter().collect();
                while i < end + 2 { bump!(); }
                out.push(Token { tok: Tok::Ident(format!("@decimal:{id}")), pos });
                continue;
            }
        }
        if matches!(c, '⧖' | '∂') {
            bump!();
            out.push(Token { tok: Tok::Ident("suspends".to_owned()), pos });
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '〇' {
            let mut s = String::new();
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '〇') {
                s.push(chars[i]);
                bump!();
            }
            if regex_guest && s == "regex" && chars.get(i) == Some(&'!')
                && chars.get(i+1) != Some(&'=')
                && !(chars[i..].starts_with(&['!', 'e', 'q'])
                     && chars.get(i+3).is_none_or(|c| !c.is_alphanumeric() && *c != '_'))
            {
                if !chars.get(i+1).is_some_and(|c| matches!(*c, ' ' | '\t' | '\r' | '\n' | '\x0b' | '\x0c')) {
                    return Err(Diagnostic::new(pos, E_BANG_KEYWORD_WHITESPACE,
                        "whitespace required after regex!"));
                }
                s.push('!');
                bump!();
            }
            // Ordinary identifiers and exact comparisons remain independent.
            let suffix_len = match (s.as_str(), chars.get(i + 1)) {
                ("copy", Some('!')) | ("trap", Some('?')) => 2,
                _ => 1,
            };
            if matches!(s.as_str(), "trap" | "throw" | "raise" | "panic" | "copy"
                | "take" | "move" | "borrow" | "share" | "pin" | "drop"
                | "pipe" | "rpipe" | "stop" | "expand"
                | "checkpoint" | "fork" | "migrate" | "hibernate"
                | "restore" | "suspend" | "resume" | "terminate")
                && chars.get(i) == Some(&'!') && chars.get(i + 1) != Some(&'=')
                && !(chars.get(i + 1) == Some(&'e') && chars.get(i + 2) == Some(&'q')
                    && chars.get(i + 3).map_or(true, |c| !c.is_alphanumeric() && *c != '_'))
                && !chars.get(i + suffix_len).is_some_and(|c| matches!(*c, ' ' | '\t' | '\r' | '\n' | '\u{b}' | '\u{c}'))
            {
                return Err(Diagnostic::new(pos, E_BANG_KEYWORD_WHITESPACE,
                    "whitespace required after bang keyword"));
            }
            // Match complete adjacent identifier tokens across lexical trivia.
            if s == "fail" {
                if let Some(previous) = out.last() {
                    if matches!(&previous.tok, Tok::Ident(name) if name == "rt") {
                        return Err(Diagnostic::new(previous.pos, E_REMOVED_RT_FAIL,
                            "use typed throw! or raise!"));
                    }
                }
            }
            // Generator delegation is a single contiguous lexical spelling.
            // Do not consume a separated star: `yield *value` is not `yield*`.
            let tok = if s == "yield" && chars.get(i) == Some(&'*') {
                bump!();
                Tok::YieldStar
            } else {
                // The dot of `end.` is a terminator, not a member access.
                let member = match out.as_slice() {
                    [.., Token { tok: Tok::Ident(end), .. }, Token { tok: Tok::Dot, .. }] => end != "end",
                    [.., Token { tok: Tok::Dot, .. }] => true,
                    _ => false,
                };
                Tok::Ident(if s == "susp" {
                    "suspends".to_owned()
                } else {
                    canonical_after(member.then_some("."), &s).to_owned()
                })
            };
            out.push(Token { tok, pos });
            continue;
        }
        if c.is_ascii_digit() {
            let mut digits = String::new();
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                if chars[i] != '_' {
                    digits.push(chars[i]);
                }
                bump!();
            }
            if i < chars.len() && (chars[i] == 'x' || chars[i] == 'X' || chars[i] == 'b' || chars[i] == 'o') && digits == "0" {
                return Err(Diagnostic::new(
                    pos,
                    "E_INTEGER_LITERAL",
                    "only decimal integer literals are supported",
                ));
            }
            // Float literals follow the Java lexer exactly: digits '.' digits,
            // and/or an exponent e/E [+-] digits; '_' separators allowed.
            let mut floating = false;
            if i < chars.len() && chars[i] == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
                floating = true;
                digits.push('.');
                bump!();
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    if chars[i] != '_' {
                        digits.push(chars[i]);
                    }
                    bump!();
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                floating = true;
                digits.push('e');
                bump!();
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    digits.push(chars[i]);
                    bump!();
                }
                if !(i < chars.len() && chars[i].is_ascii_digit()) {
                    return Err(Diagnostic::new(pos, "E_FLOAT_LITERAL", "malformed exponent"));
                }
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    if chars[i] != '_' {
                        digits.push(chars[i]);
                    }
                    bump!();
                }
            }
            if i < chars.len() && chars[i] == 'i' && !chars.get(i + 1).is_some_and(|d| d.is_alphanumeric() || *d == '_' || *d == '〇') {
                return Err(Diagnostic::new(
                    pos,
                    "E_UNSUPPORTED_TYPE",
                    "imaginary literals are not supported by the browser compiler yet",
                ));
            }
            if i < chars.len() && (chars[i].is_alphabetic() || chars[i] == '_' || chars[i] == '〇') {
                return Err(Diagnostic::new(pos, "E_INTEGER_LITERAL", "malformed integer literal"));
            }
            if floating {
                // Rust and Java both parse decimal text with correct rounding.
                let v: f64 = digits
                    .parse()
                    .map_err(|_| Diagnostic::new(pos, "E_FLOAT_LITERAL", "malformed float literal"))?;
                out.push(Token {
                    tok: Tok::Float(v.to_bits()),
                    pos,
                });
                continue;
            }
            let value = digits.parse::<u64>().ok().filter(|v| *v <= 1u64 << 63);
            if value.is_none() {
                return Err(Diagnostic::new(
                    pos,
                    "E_INTEGER_RANGE",
                    "integer literal does not fit in a signed 64-bit int",
                ));
            }
            let v = value.unwrap();
            out.push(Token {
                tok: Tok::Int(if v == 1u64 << 63 { None } else { Some(v) }),
                pos,
            });
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            bump!();
            let mut s = String::new();
            loop {
                if i >= chars.len() || chars[i] == '\n' {
                    return Err(Diagnostic::new(pos, "E_STRING", "unterminated string literal"));
                }
                let ch = chars[i];
                if ch == quote {
                    bump!();
                    break;
                }
                if ch == '\\' {
                    bump!();
                    if i >= chars.len() {
                        return Err(Diagnostic::new(pos, "E_STRING", "unterminated string literal"));
                    }
                    let e = chars[i];
                    match e {
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '\\' => s.push('\\'),
                        'u' if chars.get(i + 1) == Some(&'{') => {
                            bump!();
                            bump!();
                            let mut hex = String::new();
                            while i < chars.len() && chars[i] != '}' && hex.len() <= 6 {
                                hex.push(chars[i]);
                                bump!();
                            }
                            if i >= chars.len() || chars[i] != '}' {
                                return Err(Diagnostic::new(pos, "E_STRING", "malformed \\u{...} escape"));
                            }
                            let cp = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                            match cp {
                                Some(cp) => s.push(cp),
                                None => return Err(Diagnostic::new(pos, "E_STRING", "invalid Unicode scalar in \\u{...} escape")),
                            }
                        }
                        _ if regex_guest && matches!(out.as_slice(),
                            [.., Token {tok: Tok::Ident(name), ..}, Token {tok: Tok::LParen, ..}]
                            if name == "Regex") => {
                            return Err(Diagnostic::new(pos, "E_REGEX_ESCAPE",
                                "double the backslash in a quoted regex"));
                        }
                        other => s.push(other), // spec 16: unknown escape keeps the character
                    }
                    bump!();
                    continue;
                }
                s.push(ch);
                bump!();
                if s.len() > MAX_STRING_BYTES {
                    return Err(Diagnostic::new(pos, "E_SOURCE_LIMIT", "string literal is too long"));
                }
            }
            out.push(Token { tok: Tok::Str(s), pos });
            continue;
        }
        let next = chars.get(i + 1).copied();
        let (tok, len) = match (c, next) {
            ('(', _) => (Tok::LParen, 1),
            (')', _) => (Tok::RParen, 1),
            ('{', _) => (Tok::LBrace, 1),
            ('}', _) => (Tok::RBrace, 1),
            ('[', _) => (Tok::LBracket, 1),
            (']', _) => (Tok::RBracket, 1),
            (';', _) => (Tok::Semi, 1),
            (',', _) => (Tok::Comma, 1),
            (':', Some(':')) => (Tok::ColonColon, 2),
            (':', _) => (Tok::Colon, 1),
            ('•', _) => (Tok::Bullet, 1),
            ('-', Some('>')) => (Tok::Arrow, 2),
            ('-', Some('-')) => (Tok::MinusMinus, 2),
            ('-', _) => (Tok::Minus, 1),
            ('+', Some('+')) => (Tok::PlusPlus, 2),
            ('+', Some('=')) => (Tok::PlusAssign, 2),
            ('+', _) => (Tok::Plus, 1),
            ('.', _) => (Tok::Dot, 1),
            ('=', Some('=')) => (Tok::EqEq, 2),
            ('=', _) => (Tok::Assign, 1),
            ('!', Some('=')) => (Tok::NotEq, 2),
            ('!', _) => (Tok::Bang, 1),
            ('¬', _) => (Tok::UnicodeNot, 1),
            ('<', Some('|')) => (Tok::PipeLt, 2),
            ('<', Some('=')) => (Tok::Le, 2),
            ('<', _) => (Tok::Lt, 1),
            ('>', Some('=')) => (Tok::Ge, 2),
            ('>', _) => (Tok::Gt, 1),
            ('*', _) => (Tok::Star, 1),
            ('/', _) => (Tok::Slash, 1),
            ('%', _) => {
                return Err(Diagnostic::new(
                    pos,
                    "E_UNSUPPORTED",
                    "removed arithmetic operator is not part of AttoLang",
                ));
            }
            ('?', _) => (Tok::Question, 1),
            ('|', Some('>')) => (Tok::PipeGt, 2),
            ('|', _) => (Tok::Pipe, 1),
            ('&', _) => (Tok::Amp, 1),
            ('^', _) => (Tok::Caret, 1),
            ('@', _) => (Tok::At, 1),
            ('`', _) => {
                return Err(Diagnostic::new(
                    pos,
                    "E_UNSUPPORTED",
                    "template strings are not supported by the browser compiler yet",
                ))
            }
            ('#', _) => {
                return Err(Diagnostic::new(
                    pos,
                    "E_UNSUPPORTED",
                    "Symbols are not supported by the browser compiler yet",
                ))
            }
            _ => return Err(Diagnostic::new(pos, "E_TOKEN", "unexpected character")),
        };
        for _ in 0..len {
            bump!();
        }
        out.push(Token { tok, pos });
    }
    out.push(Token {
        tok: Tok::Eof,
        pos: Pos { line, col },
    });
    Ok(out)
}

