//! Select exactly one test: `test "name" { t -> ... }`, alone or in a
//! `describe "name" { b -> ... }`. The parameter may be left out. Source spans come from the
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

const BLOCK_CONTEXT: &str = r#"
@CallOnly pub define class AttoBlockContext as
  val String label;
  pub constructor(String label) { self.label = label; }
  pub name(): String { return self.label; }
end
"#;

/// A `describe` around the current position.
struct Level<'a> {
    label: &'a str,
    name: String,
    bound: bool,
    /// Its head with the line breaks only, so that later lines keep their numbers.
    head: String,
    /// The statements before its first block. They run again for each case.
    setup: &'a str,
}

struct Blocks<'a> {
    source: &'a str,
    tokens: Vec<String>,
    offsets: Vec<usize>,
    selected: Option<&'a str>,
    names: BTreeSet<String>,
    listing: String,
    /// The program of the selected case, in place of its top-level block.
    entry: Option<String>,
}

fn lines(text: &str) -> String {
    text.chars().filter(|c| *c == '\n').collect()
}

impl<'a> Blocks<'a> {
    fn word(&self, i: usize) -> &str {
        self.tokens.get(i).map_or("", String::as_str)
    }

    fn starts(&self, i: usize) -> bool {
        matches!(self.word(i), "test" | "describe") && self.word(i + 1).starts_with('"')
    }

    /// Reads `{ ->`, `{ t ->`, `{ |t| ->` or `{ |Type t| ->`. Returns the arrow, and whether
    /// the block has its parameter.
    fn head(&self, open: usize, name: &str, class: &str) -> Option<(usize, bool)> {
        let word = |n: usize| self.word(open + n);
        let size = match word(1) {
            "->" => 0,
            "|" if word(2) == name && word(3) == "|" => 3,
            "|" if word(2) == class && word(3) == name && word(4) == "|" => 4,
            "|" if word(2) == name && word(3) == ":" && word(4) == class && word(5) == "|" => 5,
            bare if bare == name => 1,
            _ => return None,
        };
        let arrow = size + 1;
        (word(0) == "{" && word(arrow) == "->").then_some((open + arrow, size != 0))
    }

    /// Refuses every use of the `b` of a describe but `b.method(...)` in the statements of
    /// that describe, which is when `own` is set. An inner describe hides the outer `b`, and a
    /// copy, a part or a stored callback could still reach the outer one. The type checker has
    /// the same rule for `@CallOnly`, but it sees the describes around a test as one block.
    fn keeps_context(&self, from: usize, to: usize, own: bool) -> Result<(), String> {
        let mut level = 0;
        let mut callback = false;
        for i in from..to {
            match self.word(i) {
                "(" | "[" | "{" => level += 1,
                ")" | "]" => level -= 1,
                "}" => {
                    level -= 1;
                    callback &= level != 0;
                }
                ";" if level == 0 => callback = false,
                "->" | "=>" => callback = true,
                "b" if self.word(i - 1) != "."
                    && (!own || callback || self.word(i + 1) != "." || self.word(i + 3) != "(") =>
                {
                    return Err(error(
                        "E_DESCRIBE_ESCAPE: the b of a describe can only be called, as in b.name(), and only in the statements of that describe",
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Reads the block whose first word is at `i`. Returns the place of its closing brace.
    /// `around` has the describes that it is in, and `before` the line breaks that follow the
    /// setup of the innermost one.
    fn block(
        &mut self,
        i: usize,
        around: &mut Vec<Level<'a>>,
        before: &str,
    ) -> Result<usize, String> {
        let source = self.source;
        let describes = self.word(i) == "describe";
        let name = crate::frontend::quoted_source::decode_ordinary(self.word(i + 1))?;
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err(error("E_TEST_NAME: invalid or duplicate test name"));
        }
        let (arrow, bound) = if describes {
            self.head(i + 2, "b", "AttoBlockContext").ok_or_else(|| {
                error("E_DESCRIBE_HEAD: the parameter of a describe is named b or left out, use { b -> ... } or { -> ... }")
            })?
        } else {
            self.head(i + 2, "t", "AttoTestContext").ok_or_else(|| {
                error("E_TEST_HEAD: the parameter of a test is named t or left out, use { t -> ... } or { -> ... }")
            })?
        };
        let mut end = arrow;
        let mut level = 1;
        while level > 0 {
            end += 1;
            match self.word(end) {
                "{" => level += 1,
                "}" => level -= 1,
                "<eof>" | "" => return Err(error("E_TEST_BODY: unclosed test")),
                _ => {}
            }
        }
        let body = self.offsets[arrow] + 2;
        let has_context = around.iter().any(|level| level.bound);
        if !describes {
            if has_context {
                self.keeps_context(arrow + 1, end, false)?;
            }
            let path: Vec<_> = around
                .iter()
                .map(|l| l.name.as_str())
                .chain([name.as_str()])
                .collect();
            let name = path.join("/");
            if name.len() > 4096 || !self.names.insert(name.clone()) {
                return Err(error("E_TEST_NAME: invalid or duplicate test name"));
            }
            self.listing.push_str(&format!("ATTO_TEST_CASE\t{name}\n"));
            if self.selected == Some(name.as_str()) {
                let label = &source[self.offsets[i + 1]..self.offsets[i + 2]];
                let (kind, head, argument) = if bound {
                    ("(AttoTestContext)", "t ->", "context_for_test")
                } else {
                    ("()", "->", "")
                };
                // The body remains a real, checked callback.
                self.entry = Some(format!(
                    "pub fnc main(): int {{ val context_for_test = new AttoTestContext({}); val {kind} => void run_test_body = {{ {head}{}{before}{}{}}}; run_test_body({argument}); return 0; }}",
                    label.trim_end(),
                    setup(around),
                    lines(&source[self.offsets[i]..body]),
                    &source[body..self.offsets[end]],
                ));
            }
            return Ok(end);
        }
        let mut first = arrow + 1;
        let mut level = 0;
        while first < end && !(level == 0 && self.starts(first)) {
            match self.word(first) {
                "{" => level += 1,
                "}" => level -= 1,
                // It would end every case before its test, and the case would pass.
                "return" if level == 0 => {
                    return Err(error("E_DESCRIBE_BODY: a describe cannot return"));
                }
                "^" if level == 0 && self.word(first + 1) == ";" => {
                    return Err(error("E_DESCRIBE_BODY: a describe cannot return"));
                }
                _ => {}
            }
            first += 1;
        }
        if has_context || bound {
            self.keeps_context(arrow + 1, first, bound)?;
        }
        if first == end && end != arrow + 1 {
            return Err(error(
                "E_DESCRIBE_BODY: statements of a describe need a test after them",
            ));
        }
        around.push(Level {
            label: source[self.offsets[i + 1]..self.offsets[i + 2]].trim_end(),
            name,
            bound,
            head: format!("{before}{}", lines(&source[self.offsets[i]..body])),
            setup: &source[body..self.offsets[first]],
        });
        let start = self.offsets[first];
        while first < end {
            if !self.starts(first) {
                return Err(error(
                    "E_DESCRIBE_BODY: statements of a describe go before its first test",
                ));
            }
            let before = lines(&source[start..self.offsets[first]]);
            first = self.block(first, around, &before)? + 1;
        }
        around.pop();
        Ok(end)
    }
}

/// The contexts and statements of the describes around a test.
fn setup(around: &[Level]) -> String {
    let again = around.iter().filter(|level| level.bound).count() > 1;
    let mut declared = false;
    let mut out = String::new();
    for Level {
        label,
        bound,
        head,
        setup,
        ..
    } in around
    {
        if *bound {
            let start = match (again, std::mem::replace(&mut declared, true)) {
                (false, _) => "val b =",
                (true, false) => "let mut b =",
                (true, true) => "set b <-",
            };
            out.push_str(&format!(" {start} new AttoBlockContext({label});"));
        }
        out.push_str(head);
        out.push_str(setup);
    }
    out
}

pub fn test_blocks(source: &str, selected: Option<&str>) -> Result<String, String> {
    let (tokens, offsets) = lex_at(source)?;
    let mut blocks = Blocks {
        source,
        tokens,
        offsets,
        selected,
        names: BTreeSet::new(),
        listing: String::new(),
        entry: None,
    };
    let mut result = String::new();
    let mut depth = 0usize;
    let mut cursor = 0;
    let mut i = 0;
    while i < blocks.tokens.len() {
        match blocks.word(i) {
            "{" => depth += 1,
            "}" => depth = depth.checked_sub(1).ok_or_else(|| error("unmatched }"))?,
            _ if depth == 0 && blocks.starts(i) => {
                let start = blocks.offsets[i];
                let end = blocks.block(i, &mut Vec::new(), "")?;
                let after = blocks.offsets[end] + 1;
                result.push_str(&source[cursor..start]);
                match blocks.entry.take() {
                    Some(entry) => {
                        // What follows the case in its describe leaves only its line breaks.
                        let total = lines(&source[start..after]).len();
                        let rest = total.saturating_sub(lines(&entry).len());
                        result.push_str(&entry);
                        result.push_str(&"\n".repeat(rest));
                    }
                    None => result.push_str(&lines(&source[start..after])),
                }
                result.push('\n');
                cursor = after;
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return Err(error("E_TEST_BODY: unmatched brace"));
    }
    let Blocks {
        tokens,
        names,
        listing,
        ..
    } = blocks;
    if selected.is_none() {
        return Ok(listing);
    }
    if let Some(name) = selected {
        if !names.contains(name) {
            return Err(error("E_TEST_NAME: unknown test"));
        }
        result.push_str(&source[cursor..]);
        if tokens.iter().any(|word| word == "create_probe") {
            result.push_str(
                r#"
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
"#,
            );
            result.push_str(&CONTEXT.replace("  pub val String name;", concat!(
                "  pub val String name;\n",
                "  pub create_probe<T>(): TestProbeInbox<T> { return new TestProbeInbox<T>(process.test_probe_new()); }",
            )));
        } else {
            result.push_str(CONTEXT);
        }
        result.push_str(BLOCK_CONTEXT);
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
    fn select(source: &str, name: &str) -> String {
        test_blocks(source, Some(name)).unwrap()
    }

    #[test]
    fn a_test_has_the_parameter_t_or_none() {
        for head in [
            "",
            "t",
            "|t|",
            "|AttoTestContext t|",
            "|t: AttoTestContext|",
        ] {
            let source = format!("test \"one\" {{ {head} -> work(); }}");
            assert_eq!(test_blocks(&source, None).unwrap(), "ATTO_TEST_CASE\tone\n");
            let program = select(&source, "one");
            let (kind, call) = if head.is_empty() {
                (
                    "val () => void run_test_body = { -> work(); };",
                    "run_test_body();",
                )
            } else {
                (
                    "val (AttoTestContext) => void run_test_body = { t -> work(); };",
                    "run_test_body(context_for_test);",
                )
            };
            assert!(
                program.contains(kind) && program.contains(call),
                "{program}"
            );
        }
        for head in [
            "u",
            "_",
            "|u|",
            "|AttoTestContext u|",
            "|int t|",
            "||",
            "t, u",
            "(t)",
            "b",
        ] {
            let why = test_blocks(&format!("test \"bad\" {{ {head} -> }}"), None).unwrap_err();
            assert!(why.contains("E_TEST_HEAD"), "{head}: {why}");
        }
    }

    #[test]
    fn a_describe_groups_tests_and_repeats_its_setup() {
        let source = r#"describe "math" { b ->
  val int two = 2;
  test "adds" { ->
    check(two);
  }
  describe "deep" { ->
    val int three = 3;
    test "multiplies" { t -> t.assert_true(three == 3); }
  }
}
describe "empty" { b ->


}
test "alone" { -> }
pub fnc last(): void { return; }"#;
        assert_eq!(
            test_blocks(source, None).unwrap(),
            "ATTO_TEST_CASE\tmath/adds\nATTO_TEST_CASE\tmath/deep/multiplies\nATTO_TEST_CASE\talone\n"
        );
        let adds = select(source, "math/adds");
        assert!(
            adds.contains(r#"{ -> val b = new AttoBlockContext("math");"#),
            "{adds}"
        );
        assert!(adds.contains("val int two = 2;") && !adds.contains("val int three"));
        let deep = select(source, "math/deep/multiplies");
        assert!(deep.contains("val int two = 2;") && deep.contains("val int three = 3;"));
        assert!(!deep.contains("check(two)"));
        // Errors name the line that the programmer wrote. Each top-level block adds one
        // line break after itself.
        let line = |text: &str, part: &str| text[..text.find(part).unwrap()].matches('\n').count();
        assert_eq!(line(&adds, "check(two)"), line(source, "check(two)"));
        assert_eq!(line(&deep, "t.assert_true"), line(source, "t.assert_true"));
        assert_eq!(
            line(&deep, "pub fnc last") - 3,
            line(source, "pub fnc last")
        );
        assert!(test_blocks(source, Some("adds")).is_err());
    }

    #[test]
    fn nested_describes_each_have_their_own_context() {
        let source = r#"describe "a" { b -> one(b.name()); describe "c" { b -> two(b.name()); test "d" { -> } } }"#;
        let program = select(source, "a/c/d");
        let order = [
            "let mut b = new AttoBlockContext(\"a\");",
            "one(b.name())",
            "set b <- new AttoBlockContext(\"c\");",
            "two(b.name())",
        ];
        let places: Vec<_> = order
            .iter()
            .map(|part| program.find(part).expect(part))
            .collect();
        assert!(places.is_sorted(), "{program}");
    }

    #[test]
    fn the_context_of_a_describe_has_no_second_name() {
        let inner = r#"describe "inner" { b -> test "a" { -> } }"#;
        for bad in [
            "set x <- b;",
            "val x = b;",
            "x = b;",
            "keep(b);",
            "val x = [b];",
            "val x = yes ? b : c;",
            "val int b = 1;",
            "val x = b.name;",
            "val x = b.name::ref;",
            "check(b.name == 1);",
            "val x = { -> return b.name(); };",
            "val x = || -> b.name();",
            "keep(1, { -> b.name() });",
        ] {
            let source = format!(r#"describe "outer" {{ b -> {bad} {inner} }}"#);
            let why = test_blocks(&source, None).expect_err(bad);
            assert!(why.contains("E_DESCRIBE_ESCAPE"), "{bad}: {why}");
        }
        // The outer b is still there in an inner describe without one, and in a test.
        for bad in [
            r#"describe "o" { b -> describe "i" { -> val x = b; test "a" { -> } } }"#,
            r#"describe "o" { b -> test "a" { -> val x = b; } }"#,
            r#"describe "o" { b -> describe "i" { -> test "a" { -> keep(b); } } }"#,
            // A call would reach the outer block too.
            r#"describe "o" { b -> describe "i" { -> b.name(); test "a" { -> } } }"#,
            r#"describe "o" { b -> test "a" { -> b.name(); } }"#,
        ] {
            let why = test_blocks(bad, None).expect_err(bad);
            assert!(why.contains("E_DESCRIBE_ESCAPE"), "{bad}: {why}");
        }
        for good in [
            r#"describe "o" { b -> val x = b.name(); each list { n -> use(n); } val y = b.name(); test "a" { -> } }"#,
            r#"describe "o" { b -> val x = y.b; test "a" { -> val z = y.b; } }"#,
            // Without the parameter, b is an ordinary name.
            r#"describe "o" { -> val b = 1; val x = b; test "a" { -> val f = { |int a, int b| -> a + b }; } }"#,
            r#"test "a" { t -> val b = 1; val x = b; }"#,
        ] {
            assert!(test_blocks(good, None).is_ok(), "{good}");
        }
    }

    #[test]
    fn a_describe_refuses_what_would_not_run() {
        for (source, code) in [
            (r#"describe "x" { t -> }"#, "E_DESCRIBE_HEAD"),
            (
                r#"describe "x" { |AttoTestContext b| -> }"#,
                "E_DESCRIBE_HEAD",
            ),
            (r#"describe "x" { -> work(); }"#, "E_DESCRIBE_BODY"),
            (
                r#"describe "x" { -> test "a" { -> } work(); }"#,
                "E_DESCRIBE_BODY",
            ),
            (
                r#"describe "x" { -> return; test "a" { -> } }"#,
                "E_DESCRIBE_BODY",
            ),
            (
                r#"describe "x" { -> test "a" { -> } test "a" { -> } }"#,
                "E_TEST_NAME",
            ),
            (r#"describe " " { -> }"#, "E_TEST_NAME"),
            (r#"describe "x" { -> test "a" { -> }"#, "E_TEST_BODY"),
        ] {
            let why = test_blocks(source, None).unwrap_err();
            assert!(why.contains(code), "{source}: {why}");
        }
        // The same name in two groups is two cases.
        let two = r#"describe "x" { -> test "a" { -> } } describe "y" { -> test "a" { -> } }"#;
        assert_eq!(test_blocks(two, None).unwrap().lines().count(), 2);
    }

    #[test]
    fn refuses_invalid_heads_and_duplicates() {
        for head in ["_", "|x,y|", "(int x)", "|int t|", "||", "x,y"] {
            assert!(test_blocks(&format!("test \"bad\" {{ {head} -> }}"), None).is_err());
        }
        assert!(test_blocks("test \"a\" { t -> } test \"a\" { t -> }", None).is_err());
    }
}
