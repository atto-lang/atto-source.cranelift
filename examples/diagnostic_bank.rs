#[path = "../src/frontend.rs"]
mod frontend;

fn main() {
    for token in ["throw!", "raise!", "panic!", "copy!!", "trap!?"] {
        let src = format!("fnc main() : int {{ {token}x; return 1; }}");
        assert!(
            frontend::parse(&src)
                .unwrap_err()
                .starts_with("E_BANG_KEYWORD_WHITESPACE:")
        );
    }
    for gap in [" ", " /* gap */ ", "\n"] {
        let src = format!("fnc main() : int {{ rt{gap}fail; return 1; }}");
        assert!(
            frontend::parse(&src)
                .unwrap_err()
                .starts_with("E_REMOVED_RT_FAIL:")
        );
    }
    for trivia in ["", "/* rt fail; throw!x; */", "// rt fail;\n"] {
        let src = format!("fnc main() : int {{ {trivia} return 1; }}");
        frontend::parse(&src).unwrap();
    }
    for text in [
        "trap!? x",
        "copy!! x",
        "throw! x",
        "trap!=x",
        "trap!eq x",
        "thrower!x",
    ] {
        if let Err(err) = frontend::parse(&format!("fnc main():int{{return {text};}}")) {
            assert!(!err.starts_with("E_BANG_KEYWORD_WHITESPACE"), "{text}");
        }
    }
}
