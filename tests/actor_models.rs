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

/// An enum with Strings, a function, a loop, a failure, a stop and a stop hook.
#[test]
fn a_whole_program() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor-models");
    let read = |name: &str| fs::read_to_string(base.join(name)).unwrap();
    let printed = model("till", &read("till.atto")).unwrap();
    assert_eq!(printed, read("till.actors"), "the model of till.atto");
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
    let many = "for (let int i = 0; i < 2; set i <- i + 1) { val more = await spawn Box(); }";
    let joined = "val String s = \"n\" + to_string(mail.value); self.handle_state(critical-write |s2| -> { s2.last = s; });";
    for (name, source, reason) in [
        (
            "loop",
            program("", "stdio.println(\"got\");", many),
            "an actor that is started in a loop",
        ),
        (
            "joined",
            program("let String last = \"\";", joined, send),
            "a String that is put together and then kept, sent or compared",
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
