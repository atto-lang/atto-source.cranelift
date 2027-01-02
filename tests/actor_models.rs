//! `print-actor-model-v1`: a program's actors as input for `atto-model-checker`.
//! `scripts/check-actor-models.sh` compares such models with what compiled
//! programs do.
use std::{fs, path::Path, process::Command};

fn model(name: &str, source: &str) -> Result<String, String> {
    let file = format!("atto-actor-model-{name}-{}.atto", std::process::id());
    let path = std::env::temp_dir().join(file);
    fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("print-actor-model-v1")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(&path).unwrap();
    match out.status.success() {
        true => Ok(String::from_utf8(out.stdout).unwrap()),
        false => Err(String::from_utf8(out.stderr).unwrap()),
    }
}

/// Each program says what it shows.
#[test]
fn whole_programs() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor-models");
    let read = |name: &str| fs::read_to_string(base.join(name)).unwrap();
    for name in ["till", "workshop", "broken", "family", "scopes"] {
        let printed = model(name, &read(&format!("{name}.atto"))).unwrap();
        let expected = read(&format!("{name}.actors"));
        assert_eq!(printed, expected, "the model of {name}.atto");
    }
}

fn program(fields: &str, receive: &str, main: &str) -> String {
    format!(
        "define actor Box as
  state {{ let int n = 0; {fields} }}
  susp receive(ActorMail<int> mail): void using state.read, state.write {{ {receive} }}
end
pub susp fnc main(): int {{
  val box = await spawn Box();
  {main}
  return 0;
}}
"
    )
}

/// What the model cannot express is refused. It is never left out silently.
#[test]
fn says_what_it_cannot_express() {
    let send = "box.send(1);";
    assert!(model("plain", &program("", "stdio.println(\"got\");", send)).is_ok());
    for (name, source, reason) in [
        (
            "recursion",
            format!(
                "fnc down(int n): int {{ if n eq 0 do return 0; fi return down(n - 1); }}\n{}",
                program("", "stdio.println(down(mail.value));", send)
            ),
            "a recursive function",
        ),
        (
            "captured-task",
            program(
                "",
                "stdio.println(\"got\");",
                "val Future<int> t = task<int> { return 1; };
                 val u = task<int> { return await t; };
                 stdio.println(await u);",
            ),
            "a task that another task takes",
        ),
        (
            "characters",
            program(
                "",
                "val String s = to_string(mail.value); stdio.println(s.length);",
                send,
            ),
            "the contents of a String",
        ),
        (
            "none",
            "pub susp fnc main(): int { return 0; }".into(),
            "the program has no general actors",
        ),
    ] {
        let error = model(name, &source).unwrap_err();
        assert!(
            error.contains(&format!("E_MODEL: {reason}")),
            "{name}: {error}"
        );
    }
}
