//! Bounded tokenization for closed regex guests. Outside the typed constant
//! prefix the caller retains the ordinary Cranelift parser.
use super::{BAD, LIMIT, R};
#[derive(Debug, PartialEq, Clone)]
pub(super) enum Tok {
    Ident(String),
    Int(Option<u64>),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Semi,
    Comma,
    Colon,
    Assign,
    Arrow,
    Lt,
    Gt,
    Eof,
}
pub(super) struct Token {
    pub tok: Tok,
    pub pos: usize,
}

pub(super) fn scan(source: &str) -> R<Option<Vec<Token>>> {
    use Tok::*;
    let chars: Vec<_> = source.chars().collect();
    let mut i = 0;
    let mut out: Vec<Token> = vec![];
    while i < chars.len() {
        let pos = i;
        let c = chars[i];
        if matches!(c, ' ' | '\r' | '\n' | '\t' | '\x0b' | '\x0c') {
            i += 1;
            continue;
        }
        if chars[i..].starts_with(&['/', '/']) {
            while i < chars.len() && !matches!(chars[i], '\r' | '\n') {
                i += 1
            }
            continue;
        }
        if chars[i..].starts_with(&['/', '*']) {
            let mut depth = 1;
            i += 2;
            while depth != 0 {
                if i >= chars.len() {
                    return Err(BAD);
                }
                if chars[i..].starts_with(&['/', '*']) {
                    depth += 1;
                    i += 2
                } else if chars[i..].starts_with(&['*', '/']) {
                    depth -= 1;
                    i += 2
                } else {
                    i += 1
                }
            }
            continue;
        }
        if out.len() >= 32768 {
            return Err(LIMIT);
        }
        if out.len() < 2 && !c.is_ascii_alphabetic() {
            return Ok(None);
        }
        i += 1;
        let tok = match c {
            'a'..='z' | 'A'..='Z' | '_' => {
                while chars
                    .get(i)
                    .is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_')
                {
                    i += 1
                }
                let mut word: String = chars[pos..i].iter().collect();
                if (out.is_empty() && word != "const")
                    || (out.len() == 1 && word != "Regex" && word != "Pattern")
                {
                    return Ok(None);
                }
                if word == "regex" && chars.get(i) == Some(&'!') {
                    i += 1;
                    if !matches!(
                        chars.get(i),
                        Some(' ' | '\r' | '\n' | '\t' | '\x0b' | '\x0c')
                    ) {
                        return Err("E_BANG_KEYWORD_WHITESPACE");
                    }
                    word.push('!');
                }
                Ident(crate::frontend::primitive_spelling::canonical(&word).to_owned())
            }
            '0'..='9' => {
                while chars
                    .get(i)
                    .is_some_and(|x| x.is_ascii_digit() || *x == '_')
                {
                    i += 1
                }
                if chars.get(i).is_some_and(|x| x.is_ascii_alphabetic()) {
                    return Err(BAD);
                }
                let s: String = chars[pos..i].iter().filter(|&&x| x != '_').collect();
                Int(s.parse::<i64>().ok().map(|v| v as u64))
            }
            '"' | '\'' => {
                let mut s = String::new();
                loop {
                    let v = *chars.get(i).ok_or(BAD)?;
                    i += 1;
                    if v == c {
                        break;
                    }
                    if matches!(v, '\n' | '\r' | '\0') {
                        return Err(BAD);
                    }
                    if v != '\\' {
                        s.push(v);
                        continue;
                    }
                    let esc = *chars.get(i).ok_or(BAD)?;
                    i += 1;
                    s.push(match esc {
                        'r' => '\r',
                        'n' => '\n',
                        't' => '\t',
                        '\\' | '\'' | '"' => esc,
                        'u' if chars.get(i) == Some(&'{') => {
                            i += 1;
                            let start = i;
                            while chars.get(i).is_some_and(|c| c.is_ascii_hexdigit()) {
                                i += 1
                            }
                            if !(1..=6).contains(&(i - start)) || chars.get(i) != Some(&'}') {
                                return Err(BAD);
                            }
                            let hex: String = chars[start..i].iter().collect();
                            i += 1;
                            u32::from_str_radix(&hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .ok_or(BAD)?
                        }
                        _ => return Err("E_REGEX_ESCAPE"),
                    });
                }
                Str(s)
            }
            '@' if chars[i..].starts_with(&['|', '$', '{']) => {
                i += 3;
                let start = i;
                while chars
                    .get(i)
                    .is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_')
                {
                    i += 1
                }
                if start == i || !chars[i..].starts_with(&['}', '|']) {
                    return Err(BAD);
                }
                let name: String = chars[start..i].iter().collect();
                i += 2;
                Ident(format!("@decimal:{name}"))
            }
            '-' if chars.get(i) == Some(&'>') => {
                i += 1;
                Arrow
            }
            '(' => LParen,
            ')' => RParen,
            '[' => LBracket,
            ']' => RBracket,
            '{' => LBrace,
            '}' => RBrace,
            ';' => Semi,
            ',' => Comma,
            ':' => Colon,
            '=' => Assign,
            '<' => Lt,
            '>' => Gt,
            _ => return Err(BAD),
        };
        out.push(Token { tok, pos });
    }
    out.push(Token { tok: Eof, pos: i });
    Ok(Some(out))
}
