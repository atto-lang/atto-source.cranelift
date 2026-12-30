//! cargo run --example diagnostics_v4 -- SHA < main.atto
//! Exit 1 for supported scalar frontend rejections, 2 otherwise.
#[allow(dead_code)]
#[path = "../src/frontend.rs"]
mod frontend;
#[path = "../src/sha256.rs"]
mod sha256;
use std::{io::Read, process::ExitCode};

fn report() -> Option<ExitCode> {
    let mut args = std::env::args().skip(1);
    let sha = args.next()?;
    if args.next().is_some()
        || sha.len() != 40
        || sha.bytes().all(|b| b == b'0')
        || !sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut source = String::new();
    std::io::stdin()
        .take(65537)
        .read_to_string(&mut source)
        .ok()?;
    if source.len() > 65536 || source.starts_with('\u{feff}') || source.contains('\0') {
        return None;
    }
    let (code, span) = frontend::diagnostic_lexical_failure(&source)?;
    let message = match code {
        "E_BANG_KEYWORD_WHITESPACE" => "whitespace required after bang keyword",
        "E_REMOVED_RT_FAIL" => "use typed throw! or raise!",
        _ => return None,
    };
    println!(
        concat!(
            r#"{{"schema":"atto-compiler-diagnostics-v4","unit":"main.atto","compiler":"atto-source.cranelift","#,
            r#""compiler_version":"frontend-v4","compiler_git_sha":"{}","source_sha256":"{}","#,
            r#""backend":"cranelift","target":"scalar","outcome":"rejected","profile_compliance":"NOT_VERIFIED","#,
            r#""diagnostics":[{{"severity":"error","phase":"lex","category":"syntax","code":"{}","message":"{}","#,
            r#""primary_span":{{"start_byte":{},"end_byte":{}}},"related":[],"expected":null,"actual":null,"rule":null,"fixes":[]}}]}}"#
        ),
        sha,
        sha256::hex_digest(source.as_bytes()),
        code,
        message,
        span.start,
        span.end
    );
    Some(ExitCode::from(1))
}

fn main() -> ExitCode {
    report().unwrap_or(ExitCode::from(2))
}

#[cfg(test)]
mod diagnostic_tests {
    use super::frontend::diagnostic_lexical_failure as inspect;

    #[test]
    fn exact_offsets_and_no_later_blame() {
        for token in [
            "throw!", "raise!", "panic!", "take!", "move!", "copy!!", "trap!?",
        ] {
            let source = format!("fnc main() : int {{ /* 😀 */ {token}x; return 1; }}");
            let (code, span) = inspect(&source).unwrap();
            assert_eq!(code, "E_BANG_KEYWORD_WHITESPACE");
            assert_eq!(&source[span], token);
        }
        let source = "fnc main() : int { rt /* nested /* x */ */ fail; }";
        let (code, span) = inspect(source).unwrap();
        assert_eq!(code, "E_REMOVED_RT_FAIL");
        assert_eq!(&source[span], "rt");
        for source in [
            "fnc main() : int { /* throw!x */ return 1; }",
            "fnc main() : int { return missing; throw!x; }",
            "fnc main() : int { trap!=x; }",
        ] {
            assert!(inspect(source).is_none(), "{source}");
        }
    }
}
