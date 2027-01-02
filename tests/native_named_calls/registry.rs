//! Standalone snapshot of atto-platform-conformance/conformance/single-line-named-calls-v1.json.
//! The platform matrix owns the full, live cross-compiler suite.
use super::Runner;
const CONNECT: &str = "fnc connect(string host, int port): int { if (host == \"api.com\") { return port; } return 0; } pub fnc main(): int { val host = \"api.com\"; val port = 443; return ";
const DIGITS: &str = "fnc f(int a, int b): int { return a * 10 + b; } pub fnc main(): int { val a = 4; val b = 2; return ";
const PAIR: &str = "fnc f(int a, int x): int { return a * 10 + x; } pub fnc main(): int { const x := 2; const y = a := 4; return ";
const THREE: &str = "fnc f(int a, int b, int c): int { return a * 10 + b + c; } pub fnc main(): int { val a = 4; val b = 2; return ";
pub(super) fn check(runner: &Runner) {
    let mut pairs = 0;
    let mut rejected = 0;
    for (id, prefix, call, control) in [
        (
            "line-explicit",
            CONNECT,
            "connect host: \"api.com\" port: 443",
            Some("connect(host: \"api.com\", port: 443);"),
        ),
        (
            "line-mixed",
            CONNECT,
            "connect :host port: 443",
            Some("connect(:host, port: 443);"),
        ),
        (
            "line-puns",
            CONNECT,
            "connect :host :port",
            Some("connect(:host, :port);"),
        ),
        ("line-scalar", DIGITS, "f a: 4 b: 2", Some("f(a: 4, b: 2);")),
        ("line-reverse", DIGITS, "f :b :a", Some("f(:b, :a);")),
        (
            "line-mixed-reverse",
            DIGITS,
            "f :b a: 4",
            Some("f(:b, a: 4);"),
        ),
        (
            "line-expression",
            DIGITS,
            "f a: f(0, 1) + 3 :b",
            Some("f(a: f(0, 1) + 3, :b);"),
        ),
        ("line-pair", PAIR, "f :y :x", Some("f(:y, :x);")),
        ("line-prefix-value", DIGITS, "f :a 4 :b", None),
        ("line-missing", DIGITS, "f :a b:", None),
        ("line-duplicate", DIGITS, "f :a a: 2 :b", None),
        ("line-unknown", DIGITS, "f :a :b c: 2", None),
        ("line-unbound", DIGITS, "f :a :missing", None),
        ("line-positional", DIGITS, "f a: 4 2", None),
        ("line-joined", DIGITS, "f a: 4:b", None),
        ("line-empty", DIGITS, "f :a :", None),
        ("line-mixed-separators", THREE, "f a: 4, b: 2 c: 1;", None),
        ("line-comma-newline", DIGITS, "f :a, :b", None),
        (
            "line-equals",
            CONNECT,
            "connect host=\"api.com\" port=443",
            Some("connect(host=\"api.com\", port=443);"),
        ),
        (
            "line-colon-equals",
            CONNECT,
            "connect host: \"api.com\" port=443",
            Some("connect(host: \"api.com\", port=443);"),
        ),
        (
            "line-pun-equals",
            CONNECT,
            "connect :host port=443",
            Some("connect(:host, port=443);"),
        ),
        (
            "line-equals-reverse",
            DIGITS,
            "f b = 2 a=4",
            Some("f(b = 2, a=4);"),
        ),
        ("line-equals-pun", DIGITS, "f a=4 :b", Some("f(a=4, :b);")),
        ("line-equals-duplicate", DIGITS, "f a: 4 a=2 :b", None),
        ("line-equals-missing", DIGITS, "f :a b=", None),
        ("line-equality-label", DIGITS, "f :a b==2", None),
    ] {
        let source = format!("{prefix}{call}\n}}");
        if let Some(control) = control {
            let bare = runner.compile(id, &source, None);
            let regular = runner.compile(id, &format!("{prefix}{control}\n}}"), None);
            assert!(bare == regular, "{id}: bare call changed emitted bytes");
            pairs += 1;
        } else {
            runner.compile(id, &source, Some(""));
            rejected += 1;
        }
    }
    assert_eq!((pairs, rejected), (13, 13));
    println!("Registry passed {pairs} artifact pairs and {rejected} rejections");
}
