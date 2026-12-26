//! Cross-backend Unicode census for the production declaration identity encoder.
#[path = "../src/incremental_declaration_id.rs"]
mod incremental_declaration_id;
use incremental_declaration_id::DeclId;

// Independent scalar-to-UTF-8 reference, without char::encode_utf8.
fn reference(cp: u32) -> ([u8; 4], usize) {
    let c = |n: u32| (0x80 | (n & 63)) as u8;
    if cp <= 0x7f {
        ([cp as u8, 0, 0, 0], 1)
    } else if cp <= 0x7ff {
        ([(0xc0 | (cp >> 6)) as u8, c(cp), 0, 0], 2)
    } else if cp <= 0xffff {
        ([(0xe0 | (cp >> 12)) as u8, c(cp >> 6), c(cp), 0], 3)
    } else {
        (
            [(0xf0 | (cp >> 18)) as u8, c(cp >> 12), c(cp >> 6), c(cp)],
            4,
        )
    }
}

#[test]
fn every_unicode_scalar_name() {
    let base = DeclId {
        package_instance: "workspace:shop",
        scope_kind: "namespace",
        scope: "net.http",
        enclosing: &[],
        kind: "function",
        name: "send",
        overload: &[],
    };
    let baseline = base.canonical().unwrap();
    let prefix = baseline.len() - 12;
    let mut accepted = 0;
    let mut rejected_controls = 0;
    let mut invalid_scalars = 0;
    let mut widths = [0; 4];
    for cp in 0..=0x10ffff {
        let Some(ch) = char::from_u32(cp) else {
            assert!((0xd800..=0xdfff).contains(&cp));
            invalid_scalars += 1;
            continue;
        };
        let mut storage = [0; 4];
        let name = ch.encode_utf8(&mut storage);
        let actual = DeclId { name, ..base }.canonical();
        if cp < 32 || cp == 127 {
            assert!(actual.is_err(), "accepted control U+{cp:04X}");
            rejected_controls += 1;
            continue;
        }
        let (expected, n) = reference(cp);
        let actual = actual.unwrap();
        assert_eq!(actual.len(), prefix + 8 + n);
        assert_eq!(&actual[..prefix], &baseline[..prefix]);
        assert_eq!(&actual[prefix..prefix + 4], &(n as u32).to_be_bytes());
        assert_eq!(&actual[prefix + 4..prefix + 4 + n], &expected[..n]);
        assert_eq!(&actual[prefix + 4 + n..], &[0; 4]);
        widths[n - 1] += 1;
        accepted += 1;
    }
    assert_eq!(accepted, 1_112_031);
    assert_eq!(rejected_controls, 33);
    assert_eq!(invalid_scalars, 2_048);
    assert_eq!(widths, [95, 1920, 61440, 1048576]);
    println!(
        "DECL_ID_UNICODE accepted={accepted} controls={rejected_controls} invalid_scalars={invalid_scalars} widths={widths:?}"
    );
}
