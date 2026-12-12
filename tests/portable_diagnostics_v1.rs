use std::{fs, process::Command};
#[test]
fn portable_jsonl_cli() {
    let root = std::env::temp_dir().join(format!("atto-clif-jsonl-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let run = |name: &str, source: Option<&str>| {
        let path = root.join(name);
        if let Some(source) = source {
            fs::write(&path, source).unwrap();
        }
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .args(["--diagnostic-format=jsonl", "--check"])
            .arg(path)
            .output()
            .unwrap()
    };
    let valid = run(
        "valid.atto",
        Some("pub fnc main(): int {\n  return 42;\n}\n"),
    );
    assert!(valid.status.success() && valid.stdout.is_empty() && valid.stderr.is_empty());
    for source in [
        "pub fnc main(): int {\n  return nonexistent_symbol;\n}\n",
        "// é 😀\r\npub fnc main(): int {\r\n  return nonexistent_symbol;\r\n}\r\n",
    ] {
        let out = run("unresolved.atto", Some(source));
        let start = source.find("nonexistent_symbol").unwrap();
        let end = start + 18;
        let expected = format!(
            "{{\"schemaVersion\":1,\"code\":\"ATTO-E-NAME-UNRESOLVED\",\"severity\":\"error\",\"phase\":\"resolve\",\"message\":\"Cannot resolve name 'nonexistent_symbol'.\",\"subject\":\"nonexistent_symbol\",\"primary\":{{\"file\":\"unresolved.atto\",\"startByte\":{start},\"endByte\":{end}}},\"related\":[],\"fixes\":[]}}\n"
        );
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, expected.as_bytes());
    }
    for source in [
        "pub fnc main(): int {return await;}",
        "pub fnc main(): int {return Option;}",
        "pub fnc main(): int {return missing; trailing;}",
    ] {
        let out = run("unsupported.atto", Some(source));
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("ATTO-E-CAPABILITY-UNSUPPORTED")
        );
    }
    let missing = run("missing_file.atto", None);
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    let err = String::from_utf8(missing.stderr).unwrap();
    assert!(err.contains("ATTO-E-IO") && !err.contains("missing_file"));

    for source in [
        "\u{feff}pub fnc main(): int { return 42; }",
        "// \0 comment\npub fnc main(): int { return 42; }",
        "// \0 comment\npub fnc main(): int { return nonexistent_symbol; }",
    ] {
        let out = run("invalid_transport.atto", Some(source));
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1);
        assert!(stderr.contains("\"code\":\"ATTO-E-IO\""));
        assert_eq!(
            fs::read_to_string(root.join("invalid_transport.atto")).unwrap(),
            source
        );
    }
}
