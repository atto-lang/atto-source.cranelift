//! Canonical unsigned storage codec reference, not a persistence adapter.
pub fn encode(n: u64) -> [u8; 8] { n.to_be_bytes() }
pub fn decode(bytes: &[u8]) -> Option<u64> {
    let fixed: [u8; 8] = bytes.try_into().ok()?;
    Some(u64::from_be_bytes(fixed))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_boundaries_and_order() {
        let values = [0, 1, (1u64 << 63) - 1, 1u64 << 63, u64::MAX - 1, u64::MAX];
        let expected = [
            "0000000000000000", "0000000000000001", "7fffffffffffffff",
            "8000000000000000", "fffffffffffffffe", "ffffffffffffffff",
        ];
        for (i, &a) in values.iter().enumerate() {
            let bytes = encode(a);
            let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("");
            assert_eq!(hex, expected[i]);
            assert_eq!(decode(&bytes), Some(a));
            for &b in &values {
                assert_eq!(bytes.cmp(&encode(b)), a.cmp(&b));
            }
        }
        for n in [0, 7, 9] {
            assert_eq!(decode(&vec![0; n]), None);
        }
    }
}
