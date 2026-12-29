use orescranelift::frontend::parse;

#[test]
fn canonical_filesession_denial_is_explicit_and_scalar_recovers() {
    // Declaration-level denial only, not protocol graph or affine analysis.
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
        let err = parse(source).expect_err(name);
        assert!(
            err.contains("E_PROTOCOL_RUNTIME_UNSUPPORTED"),
            "{name}: {err}"
        );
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
