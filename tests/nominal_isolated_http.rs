//! HTTP claim tickets use the source HTTP descriptor's isolation flag.
use std::{fs, process::Command};

const ECHO: &str = r#"
define isolated actor Echo as
  susp receive(ActorMail<String> mail): void {
    val request = http.claim(mail.value);
    await request.respond(200, "text/plain", "echo");
    return;
  }
end
"#;

#[test]
fn isolation_accepts_http_tickets_but_rejects_raw_strings() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("http-isolated-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.canonicalize().unwrap().join("handler.atto");
    let check = |source: &str| {
        fs::write(&path, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("check-nominal-source-v1")
            .arg(&path)
            .output()
            .unwrap()
    };
    let accepted = check(ECHO);
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );

    // HTTP in the same graph must not enable isolation for a raw String.
    let invalid = format!(
        "{ECHO}\ndefine isolated actor Quiet as
           receive(String line): void {{ stdio.println(line); }}
         end"
    );
    let rejected = check(&invalid);
    fs::remove_dir_all(dir).unwrap();
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(!rejected.status.success());
    assert!(
        error.contains("Quiet") && error.contains("can be isolated yet"),
        "{error}"
    );
}
