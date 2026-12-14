//! Host codec only for Option<Result<i64,String>>. No mailbox or CONTROL authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    None,
    SomeOk(i64),
    SomeErr(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Header,
    Length,
    Utf8,
    Tag,
}
pub const MAX_ERROR_BYTES: usize = 256;
const HEADER: &[u8; 6] = b"ATAD\x01\x01";

pub fn encode(value: &Value) -> Result<Vec<u8>, WireError> {
    let mut out = HEADER.to_vec();
    match value {
        Value::None => out.push(0),
        Value::SomeOk(n) => {
            out.push(1);
            out.extend(n.to_le_bytes());
        }
        Value::SomeErr(s) => {
            if s.len() > MAX_ERROR_BYTES {
                return Err(WireError::Length);
            }
            out.push(2);
            out.extend((s.len() as u16).to_le_bytes());
            out.extend(s.as_bytes());
        }
    }
    Ok(out)
}

pub fn decode(wire: &[u8]) -> Result<Value, WireError> {
    if !(7..=265).contains(&wire.len()) || !wire.starts_with(HEADER) {
        return Err(WireError::Header);
    }
    let payload = &wire[7..];
    match wire[6] {
        0 if payload.is_empty() => Ok(Value::None),
        1 if payload.len() == 8 => Ok(Value::SomeOk(i64::from_le_bytes(
            payload.try_into().map_err(|_| WireError::Length)?,
        ))),
        2 if payload.len() >= 2 => {
            let len = u16::from_le_bytes([payload[0], payload[1]]) as usize;
            if len > MAX_ERROR_BYTES || payload.len() != len + 2 {
                return Err(WireError::Length);
            }
            let s = std::str::from_utf8(&payload[2..]).map_err(|_| WireError::Utf8)?;
            Ok(Value::SomeErr(s.to_owned()))
        }
        0..=2 => Err(WireError::Length),
        _ => Err(WireError::Tag),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn err(payload: &[u8]) -> Vec<u8> {
        let mut wire = HEADER.to_vec();
        wire.push(2);
        wire.extend((payload.len() as u16).to_le_bytes());
        wire.extend(payload);
        wire
    }
    #[test]
    fn exact_wire_vectors_and_limits() {
        assert_eq!(encode(&Value::None).unwrap(), b"ATAD\x01\x01\x00");
        for n in [i64::MIN, -1, 0, 42, i64::MAX] {
            let mut expected = b"ATAD\x01\x01\x01".to_vec();
            expected.extend(n.to_le_bytes());
            assert_eq!(encode(&Value::SomeOk(n)).unwrap(), expected);
            assert_eq!(decode(&expected).unwrap(), Value::SomeOk(n));
        }
        for s in ["", "é", "\u{feff}", "😀", &"é".repeat(128)] {
            assert_eq!(
                encode(&Value::SomeErr(s.into())).unwrap(),
                err(s.as_bytes())
            );
            assert_eq!(
                decode(&err(s.as_bytes())).unwrap(),
                Value::SomeErr(s.into())
            );
        }
        assert_eq!(
            encode(&Value::SomeErr("é".repeat(129))),
            Err(WireError::Length)
        );
        assert!(decode(&err(&[0; 257])).is_err());
    }
    #[test]
    fn exhaustive_two_byte_utf8() {
        let mut accepted = 0;
        for a in 0u8..=255 {
            for b in 0u8..=255 {
                let valid =
                    (a < 128 && b < 128) || ((194..=223).contains(&a) && (128..=191).contains(&b));
                let wire = err(&[a, b]);
                match decode(&wire) {
                    Ok(v) => {
                        assert!(valid);
                        assert_eq!(encode(&v).unwrap(), wire);
                        accepted += 1;
                    }
                    Err(_) => assert!(!valid),
                }
            }
        }
        assert_eq!(accepted, 18304);
    }
    #[test]
    fn header_and_length_domains() {
        for tag in 3u8..=255 {
            let mut w = HEADER.to_vec();
            w.push(tag);
            assert!(decode(&w).is_err());
        }
        for n in 0u16..=65535 {
            let mut w = err(b"x");
            w[7..9].copy_from_slice(&n.to_le_bytes());
            assert_eq!(decode(&w).is_ok(), n == 1);
        }
        for index in 0..6 {
            let mut w = err(b"x");
            w[index] ^= 1;
            assert!(decode(&w).is_err());
        }
        for payload in [
            &[0xed, 0xa0, 0x80][..],
            &[0xf4, 0x90, 0x80, 0x80],
            &[0xc0, 0xaf],
            &[0xe2, 0x82],
        ] {
            assert!(decode(&err(payload)).is_err());
        }
    }
}
