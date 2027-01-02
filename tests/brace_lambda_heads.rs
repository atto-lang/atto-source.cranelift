//! Native nominal frontend. Run the shared suite with ATTO_BRACE_FIXTURES set
//! to atto-platform-conformance/fixtures/brace-lambda-heads-v1.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run, run_object};

#[test]
fn typed_and_inferred_brace_callbacks_reach_native_code() {
    let source = r#"
        fnc for_each(int users, (int) => int body): int { return body(users); }
        pub fnc main(): int {
            val users = 39;
            val extra = 1;
            val n = for_each users { |int user| -> return user + extra; }
            val inc = { |int n| -> return n + 1; };
            return for_each(n, { t -> return t + 2; }) + inc(0) - 1;
        }"#;
    assert_eq!(run(source), Some(42));
}

#[test]
fn typed_user_in_statement_position() {
    let source = r#"
define class User as
  pub val int id;
  pub constructor(int id) { self.id = id; }
end
fnc process_user(User user): void { return; }
fnc for_each(User users, (User) => void body): void { body(users); return; }
pub fnc main(): int {
  val users = new User(42);
  for_each users { |User user| ->
    process_user(user);
  }
  return 42;
}
"#;
    assert_eq!(run(source), Some(42));
}

#[test]
fn test_callbacks_receive_their_context() {
    let source = r#"
define class TestContext as
  pub val int id;
  pub constructor(int id) { self.id = id; }
end
fnc test(String name, (TestContext) => int body): int {
  val context = new TestContext(21);
  return body(context);
}
pub fnc main(): int {
  val a = test "first" { t -> return t.id; }
  val b = test "second" { |TestContext t| -> return t.id; }
  return a + b;
}
"#;
    assert_eq!(run(source), Some(42));
}

#[test]
fn grouped_method_callback_preserves_lexical_boundaries() {
    let source = r#"
define class Suite as
  pub constructor() {}
  pub run(String label, (int) => int body): int { return body(41); }
end
pub fnc main(): int {
  val suite = new Suite();
  return (suite.run /* gap */ "brace }" { t -> return t + 1; });
}
"#;
    assert_eq!(run(source), Some(42));
    let adjacent = source.replace(" /* gap */ ", "");
    assert!(compile(&adjacent).unwrap_err().contains("E_BARE_CALL_GAP"));
}

#[test]
fn brace_heads_and_boundaries_are_checked() {
    for head in [
        "(int t)",
        "(t)",
        "(int t, bool flag)",
        "t, flag",
        "int t",
        "||",
        "|t)",
        "|int t, int t|",
    ] {
        let source =
            format!("pub fnc main(): int {{ val f = {{ {head} -> return 42; }}; return 42; }}");
        assert!(compile(&source).is_err(), "accepted {head}");
    }
    let missing = "pub fnc main(): int { val n = 42 return n; }";
    assert!(compile(missing).is_err());
    let bad_type =
        "pub fnc main(): int { val (int) => int f = { |bool n| -> return 1; }; return f(0); }";
    assert!(compile(bad_type).unwrap_err().contains("E_FUNCTION_TYPE"));
}

#[test]
#[ignore = "requires the shared platform fixture checkout"]
fn shared_brace_lambda_heads() {
    let root = std::path::PathBuf::from(std::env::var_os("ATTO_BRACE_FIXTURES").unwrap());
    let cases = std::fs::read_to_string(root.join("cases.tsv")).unwrap();
    let mut failures = Vec::new();
    let mut count = 0;
    for line in cases.lines() {
        let (expect, name) = line.split_once('\t').unwrap();
        let folder = if expect == "exit_42" {
            "positive"
        } else {
            "negative"
        };
        let path = root.join(folder).join(format!("{name}.atto"));
        let source = std::fs::read_to_string(path).unwrap();
        let actual = match compile(&source) {
            Ok(object) if expect == "exit_42" => {
                format!("exit_{}", run_object(object).expect("guest failed"))
            }
            Ok(_) => "unexpected compilation".into(),
            Err(message) => {
                eprintln!("{name}: {message}");
                if message.contains("E_LAMBDA_BINDING") {
                    "binding".into()
                } else if message.contains("arity mismatch") {
                    "arity".into()
                } else if message.contains("type mismatch") {
                    "type".into()
                } else if message.contains("E_LAMBDA_HEAD")
                    || message.contains("expected identifier")
                    || message.contains("expected ->")
                    || message.contains("expected |")
                {
                    "syntax".into()
                } else {
                    message
                }
            }
        };
        if actual != expect {
            failures.push(format!("{name}: expected {expect}, got {actual}"));
        }
        count += 1;
    }
    assert!(count >= 154);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    eprintln!("PASS {count} shared brace lambda cases");
}

#[test]
#[ignore = "requires the shared platform fixture checkout"]
fn shared_postfix_callbacks() {
    let root = std::path::PathBuf::from(std::env::var_os("ATTO_BRACE_FIXTURES").unwrap());
    let manifest = std::fs::read_to_string(root.join("postfix.tsv")).unwrap();
    let mut count = 0;
    for line in manifest.lines() {
        let (expect, name) = line.split_once('\t').unwrap();
        assert_eq!(expect, "exit_42");
        let source =
            std::fs::read_to_string(root.join("postfix").join(format!("{name}.atto"))).unwrap();
        assert_eq!(run(&source), Some(42), "{name}");
        count += 1;
    }
    assert!(count >= 7);
    eprintln!("PASS {count} shared postfix callback cases");
}
