//! HOST_ONLY projection of the existing LLVM scalar logical-slot frame.
//! Not a metadata validator, release admission, or compiler integration.
use std::fs;
use std::io;
use std::path::PathBuf;

fn fields(module: &str) -> Vec<String> {
    [
        "atto-scalar-logical-slot-v1",
        "fixture/app",
        module,
        "atto-llvm-1",
        "llvm-aot-v1",
        "ownership-strict-v1",
        "i64()",
        module,
        module,
        "value",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}
fn frame(fields: &[String]) -> Option<Vec<u8>> {
    if fields.len() != 10 {
        return None;
    }
    let mut out = Vec::new();
    for field in fields {
        let b = field.as_bytes();
        if !(1..=256).contains(&b.len()) || !b.iter().all(|v| (32..=126).contains(v)) {
            return None;
        }
        out.extend_from_slice(&(b.len() as u32).to_be_bytes());
        out.extend_from_slice(b);
    }
    Some(out)
}
fn decode(bytes: &[u8]) -> Option<Vec<String>> {
    let mut pos: usize = 0;
    let mut fields = Vec::new();
    for _ in 0..10 {
        let header = bytes.get(pos..pos.checked_add(4)?)?;
        let len = u32::from_be_bytes(header.try_into().ok()?) as usize;
        if !(1..=256).contains(&len) {
            return None;
        }
        pos += 4;
        let end = pos.checked_add(len)?;
        let b = bytes.get(pos..end)?;
        if !b.iter().all(|v| (32..=126).contains(v)) {
            return None;
        }
        fields.push(std::str::from_utf8(b).ok()?.to_owned());
        pos = end;
    }
    if pos == bytes.len() {
        Some(fields)
    } else {
        None
    }
}
fn main() -> io::Result<()> {
    let mut args = std::env::args_os();
    args.next();
    let out = PathBuf::from(args.next().expect("output directory required"));
    assert!(args.next().is_none());
    fs::create_dir_all(&out)?;
    let mut truncations = 0;
    let mut suffixes = 0;
    let mut substitutions = 0;
    for module in ["cart", "tax"] {
        let f = fields(module);
        let b = frame(&f).unwrap();
        assert_eq!(b.len(), if module == "cart" { 141 } else { 138 });
        assert_eq!(decode(&b), Some(f.clone()));
        fs::write(out.join(format!("{module}.bin")), &b)?;
        for i in 0..10 {
            let mut changed = f.clone();
            changed[i].push('x');
            assert_ne!(frame(&changed).unwrap(), b);
        }
        for n in 0..b.len() {
            assert!(decode(&b[..n]).is_none());
            truncations += 1;
        }
        for byte in 0..=255u8 {
            let mut changed = b.clone();
            changed.push(byte);
            assert!(decode(&changed).is_none());
            suffixes += 1;
        }
        for i in 0..b.len() {
            for byte in 0..=255u8 {
                let mut changed = b.clone();
                changed[i] = byte;
                if let Some(fields) = decode(&changed) {
                    assert_eq!(frame(&fields).as_deref(), Some(changed.as_slice()));
                }
                substitutions += 1;
            }
        }
    }
    let mut a = fields("cart");
    let mut b = a.clone();
    a[1] = "a".into();
    a[2] = "bc".into();
    b[1] = "ab".into();
    b[2] = "c".into();
    assert_ne!(frame(&a), frame(&b));
    for invalid in ["".to_owned(), "a".repeat(257), "é".to_owned()] {
        let mut f = fields("cart");
        f[1] = invalid;
        assert!(frame(&f).is_none());
    }
    let longest = vec!["x".repeat(256); 10];
    let encoded = frame(&longest).unwrap();
    assert_eq!(encoded.len(), 2600);
    assert_eq!(decode(&encoded), Some(longest));
    assert_eq!((truncations, suffixes, substitutions), (279, 512, 71424));
    println!(
        "SCALAR_SLOT_RUST_REFERENCE_PASS golden=2 field_changes=20 truncations={truncations} suffixes={suffixes} substitutions={substitutions}"
    );
    Ok(())
}
