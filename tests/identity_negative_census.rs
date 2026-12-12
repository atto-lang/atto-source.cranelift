//! Standalone rejection corpus shared with Java and JavaScript.
//! Run from a checkout of atto-source.rs or atto-source.llvm.
#[path = "../src/incremental_declaration_id.rs"]
mod incremental_declaration_id;
use incremental_declaration_id::DeclId;
const BASE: DeclId<'static> = DeclId {
    package_instance: "workspace:shop",
    scope_kind: "namespace",
    scope: "net.http",
    enclosing: &[],
    kind: "function",
    name: "send",
    overload: &[],
};
#[test]
fn shared_ascii_controls() {
    let mut rejected = 0;
    for code in (0u8..32).chain(std::iter::once(127)) {
        let s = format!("a{}b", char::from(code));
        let fields = [s.as_str()];
        for value in [
            DeclId {
                package_instance: &s,
                ..BASE
            },
            DeclId { scope: &s, ..BASE },
            DeclId { name: &s, ..BASE },
            DeclId {
                enclosing: &fields,
                ..BASE
            },
            DeclId {
                overload: &fields,
                ..BASE
            },
            DeclId { kind: &s, ..BASE },
        ] {
            assert!(value.canonical().is_err(), "accepted control {code}");
            rejected += 1;
        }
    }
    assert_eq!(rejected, 198);
}
#[test]
fn shared_utf8_and_sequence_bounds() {
    let good = "é".repeat(256);
    let bad = "é".repeat(257);
    assert!(
        DeclId {
            package_instance: &good,
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            name: &good,
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            package_instance: &bad,
            ..BASE
        }
        .canonical()
        .is_err()
    );
    assert!(DeclId { name: &bad, ..BASE }.canonical().is_err());
    let good = vec!["x"; 128];
    let bad = vec!["x"; 129];
    assert!(
        DeclId {
            enclosing: &good,
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            overload: &good,
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            enclosing: &bad,
            ..BASE
        }
        .canonical()
        .is_err()
    );
    assert!(
        DeclId {
            overload: &bad,
            ..BASE
        }
        .canonical()
        .is_err()
    );
    let good = "é".repeat(2048);
    let bad = "é".repeat(2049);
    assert!(
        DeclId {
            enclosing: &[&good],
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            overload: &[&good],
            ..BASE
        }
        .canonical()
        .is_ok()
    );
    assert!(
        DeclId {
            enclosing: &[&bad],
            ..BASE
        }
        .canonical()
        .is_err()
    );
    assert!(
        DeclId {
            overload: &[&bad],
            ..BASE
        }
        .canonical()
        .is_err()
    );
}
#[test]
fn shared_aggregate_bounds() {
    let large = "x".repeat(4096);
    let mut seq = vec![large.as_str(); 15];
    seq.push("x");
    let initial = DeclId {
        overload: &seq,
        ..BASE
    }
    .canonical()
    .unwrap()
    .len();
    let n = 65536 - initial + 1;
    assert!((1..4096).contains(&n));
    let exact = "x".repeat(n);
    seq[15] = &exact;
    assert_eq!(
        DeclId {
            overload: &seq,
            ..BASE
        }
        .canonical()
        .unwrap()
        .len(),
        65536
    );
    let excessive = "x".repeat(n + 1);
    seq[15] = &excessive;
    assert!(
        DeclId {
            overload: &seq,
            ..BASE
        }
        .canonical()
        .is_err()
    );
}
