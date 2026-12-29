// HOST_ONLY scalar interchange candidate. Not native FFI or compiler integration.
use std::{
    env,
    fs::File,
    io::{BufWriter, Write},
};
const EXP: u64 = 0x7ff0000000000000;
const FRAC: u64 = 0x000fffffffffffff;
const CANON: u64 = 0x7ff8000000000000;
fn encode(x: u64) -> [u8; 8] {
    let normalized = if x & EXP == EXP && x & FRAC != 0 {
        CANON
    } else {
        x
    };
    normalized.to_le_bytes()
}
fn decode(b: [u8; 8]) -> Option<u64> {
    let x = u64::from_le_bytes(b);
    (encode(x) == b).then_some(x)
}
fn boolean(b: u8) -> Option<bool> {
    match b {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
fn main() -> std::io::Result<()> {
    let args: Vec<_> = env::args().collect();
    assert_eq!(args.len(), 3);
    let mut records = BufWriter::new(File::create(&args[1])?);
    let mut outcomes = BufWriter::new(File::create(&args[2])?);
    for i in 0..=255u8 {
        let v = boolean(i);
        assert_eq!(v.is_some(), i < 2);
        if let Some(b) = v {
            assert_eq!(b, i == 1);
        }
    }
    let (mut count, mut changed) = (0, 0);
    for sign in 0..2u64 {
        for e in 0..2048u64 {
            for f in [0, 1, 2, (1 << 51) - 1, 1 << 51, (1 << 51) + 1, FRAC] {
                let x = (sign << 63) | (e << 52) | f;
                let want = if e == 2047 && f != 0 { CANON } else { x };
                let b = encode(x);
                assert_eq!(decode(b), Some(want));
                assert_eq!(encode(want), b);
                let v = decode(x.to_le_bytes());
                assert_eq!(v.is_some(), x == want);
                if let Some(y) = v {
                    assert_eq!(y, x);
                } else {
                    changed += 1;
                }
                records.write_all(&b)?;
                outcomes.write_all(&[u8::from(v.is_some())])?;
                count += 1;
            }
        }
    }
    assert_eq!((count, changed), (28672, 11));
    assert_eq!(encode(1 << 63), [0, 0, 0, 0, 0, 0, 0, 128]);
    assert_eq!(encode(CANON), [0, 0, 0, 0, 0, 0, 248, 127]);
    records.flush()?;
    outcomes.flush()?;
    println!("SCALAR_WIRE_REFERENCE_PASS bool=256 f64=28672 noncanonical=11");
    Ok(())
}
