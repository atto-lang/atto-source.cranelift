//! Select exactly one named top-level block. Source spans come from the
//! nominal lexer, including nested comments, escaped labels and quoted braces.
use super::{error, lex_at};
use std::collections::BTreeSet;

const CONTEXT: &str = r#"
pub define class AttoTestContext as
  pub val String name;
  pub constructor(String label) { self.name = label; }
  pub assert_true(bool condition): void {
    if condition; do return; fi
    throw! new Error("assert_true failed");
  }
end
"#;

pub fn test_blocks(source: &str, selected: Option<&str>) -> Result<String, String> {
    let (tokens, offsets) = lex_at(source)?;
    let word = |i: usize| tokens.get(i).map_or("", String::as_str);
    let mut names = BTreeSet::new();
    let mut result = String::new();
    let mut depth = 0usize;
    let mut cursor = 0;
    let mut i = 0;
    while i < tokens.len() {
        match word(i) {
            "{" => depth += 1,
            "}" => depth = depth.checked_sub(1).ok_or_else(|| error("unmatched }"))?,
            "test" if depth == 0 && word(i + 1).starts_with('"') => {
                let label = word(i + 1);
                let name = crate::frontend::quoted_source::decode_ordinary(label)?;
                if name.trim().is_empty()
                    || name.chars().any(char::is_control)
                    || name.len() > 4096
                    || !names.insert(name.clone())
                {
                    return Err(error("E_TEST_NAME: invalid or duplicate test name"));
                }
                let open = i + 2;
                let head = open + 1;
                let (parameter, arrow) = if word(head) == "|" {
                    match (
                        word(head + 1),
                        word(head + 2),
                        word(head + 3),
                        word(head + 4),
                    ) {
                        (name, "|", _, _) => (name, head + 3),
                        ("AttoTestContext", name, "|", _) => (name, head + 4),
                        (name, ":", "AttoTestContext", "|") => (name, head + 5),
                        _ => ("", head),
                    }
                } else {
                    (word(head), head + 1)
                };
                if word(open) != "{"
                    || word(arrow) != "->"
                    || parameter == "_"
                    || !parameter.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    || !parameter
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return Err(error(
                        "E_TEST_HEAD: expected one named context, use { t -> ... }",
                    ));
                }
                let mut level = 1;
                let mut end = arrow;
                while level > 0 {
                    end += 1;
                    match word(end) {
                        "{" => level += 1,
                        "}" => level -= 1,
                        "<eof>" | "" => return Err(error("E_TEST_BODY: unclosed test")),
                        _ => {}
                    }
                }
                if selected.is_none() {
                    result.push_str(&format!("ATTO_TEST_CASE\t{name}\n"));
                } else {
                    result.push_str(&source[cursor..offsets[i]]);
                    let after = offsets[end] + 1;
                    if selected == Some(name.as_str()) {
                        // The original block remains a real, checked callback.
                        let body = &source[offsets[open]..after];
                        result.push_str(&format!("pub fnc main(): int {{ val context_for_test = new AttoTestContext({label}); val (AttoTestContext) => void run_test_body = {body}; run_test_body(context_for_test); return 0; }}"));
                    } else {
                        result.extend(source[offsets[i]..after].chars().filter(|c| *c == '\n'));
                    }
                    result.push('\n');
                    cursor = after;
                }
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return Err(error("E_TEST_BODY: unmatched brace"));
    }
    if let Some(name) = selected {
        if !names.contains(name) {
            return Err(error("E_TEST_NAME: unknown test"));
        }
        result.push_str(&source[cursor..]);
        if tokens.iter().any(|word| word == "create_probe") {
            result.push_str(r#"
pub define class TestProbe<T> as
  pub val int slot;
  pub constructor(int id) { self.slot = id; }
  pub send(T value): void { process.test_probe_send(self.slot, value); return; }
end
pub define class TestProbeInbox<T> as
  pub val int slot;
  pub constructor(int id) { self.slot = id; }
  pub ref(): TestProbe<T> { return new TestProbe<T>(self.slot); }
  pub receive_message(): T { return process.test_probe_receive(self.slot); }
  pub expect_message(T value): void { process.test_probe_expect(self.slot, value); return; }
  pub expect_no_message(): void { process.test_probe_empty(self.slot); return; }
end
"#);
            result.push_str(&CONTEXT.replace("  pub val String name;", concat!(
                "  pub val String name;\n",
                "  pub create_probe<T>(): TestProbeInbox<T> { return new TestProbeInbox<T>(process.test_probe_new()); }",
            )));
        } else {
            result.push_str(CONTEXT);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_preserves_labels_and_ignores_comments() {
        let source = r#"/* test "fake" { t -> } */ test "one" { t -> t.assert_true(true); }
test "two" { |AttoTestContext t| -> val text = "}"; }"#;
        assert_eq!(
            test_blocks(source, None).unwrap(),
            "ATTO_TEST_CASE\tone\nATTO_TEST_CASE\ttwo\n"
        );
        let selected = test_blocks(source, Some("one")).unwrap();
        assert!(!selected.contains("\"two\""));
        assert!(selected.contains("t.assert_true(true)"));
        assert!(test_blocks(source, Some("missing")).is_err());
    }
    #[test]
    fn refuses_invalid_heads_and_duplicates() {
        for head in ["", "_", "|x,y|", "(int x)", "|int t|", "||", "x,y"] {
            assert!(test_blocks(&format!("test \"bad\" {{ {head} -> }}"), None).is_err());
        }
        assert!(test_blocks("test \"a\" { t -> } test \"a\" { t -> }", None).is_err());
    }
}
