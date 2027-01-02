use orescranelift::frontend::parse;

#[test]
fn canonical_filesession_denial_is_explicit_and_scalar_recovers() {
    let cases = [
        (
            "file-session-static-valid",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-static-valid.atto"),
        ),
        (
            "file-session-legacy-equivalent",
            include_str!(
                "fixtures/actor-protocol-typestate-v1/file-session-legacy-equivalent.atto"
            ),
        ),
        (
            "file-session-header-mismatch",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-header-mismatch.atto"),
        ),
        (
            "file-session-terminal-outgoing",
            include_str!(
                "fixtures/actor-protocol-typestate-v1/file-session-terminal-outgoing.atto"
            ),
        ),
        (
            "file-session-foreign-target",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-foreign-target.atto"),
        ),
        (
            "file-session-consumed-handle",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-consumed-handle.atto"),
        ),
        (
            "file-session-read-after-close",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-read-after-close.atto"),
        ),
        (
            "file-session-read-before-open",
            include_str!("fixtures/actor-protocol-typestate-v1/file-session-read-before-open.atto"),
        ),
    ];
    for (name, source) in cases {
        let expected = match name {
            "file-session-header-mismatch" => "E_PROTOCOL_HEADER_MISMATCH",
            "file-session-terminal-outgoing" | "file-session-foreign-target" => "E_PROTOCOL_STATE",
            "file-session-consumed-handle" => "E_PROTOCOL_AFFINE_HANDLE",
            "file-session-read-after-close" | "file-session-read-before-open" => {
                "E_PROTOCOL_ILLEGAL_MESSAGE_STATE"
            }
            _ => "E_PROTOCOL_RUNTIME_UNSUPPORTED",
        };
        let err = parse(source).expect_err(name);
        assert!(err.contains(expected), "{name}: {err}");
        assert!(err.contains("DECL_KIND_UNSUPPORTED"), "{name}: {err}");
        parse("pub fnc main(): int { return 42; }").expect("scalar recovery");
    }
    for source in [
        "define /* gap */ protocol P as end",
        "define pub protocol P as end",
    ] {
        assert!(
            parse(source)
                .unwrap_err()
                .contains("E_PROTOCOL_RUNTIME_UNSUPPORTED")
        );
    }
    parse("pub fnc main(): int { /* define protocol P as end */ return 42; }")
        .expect("comment is not a declaration");
}

#[test]
fn scalar_spawn_is_still_denied() {
    assert!(parse("pub fnc main(): int { return spawn Worker(); }").is_err());
    let source =
        include_str!("fixtures/actor-protocol-typestate-v1/file-session-static-valid.atto");
    for (before, after, code) in [
        (
            "await opening?",
            "await opening",
            "E_PROTOCOL_REPLY_REQUIRED",
        ),
        (
            "closed.complete_protocol();",
            "",
            "E_PROTOCOL_TERMINAL_INCOMPLETE",
        ),
        (
            "opened_result: OpenResult",
            "opened_result: Key",
            "E_PROTOCOL_REPLY_MISMATCH",
        ),
    ] {
        let error = parse(&source.replace(before, after)).unwrap_err();
        assert!(error.contains(code), "{error}");
    }
}
