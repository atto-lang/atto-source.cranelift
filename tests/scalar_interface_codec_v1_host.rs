//! HOST_ONLY independent Rust scalar-signature codec for atto-spec#718.
use std::fs::{File, create_dir_all};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

const MAGIC: &[u8; 8] = b"ATTOABI1";
const DOMAIN: &[u8] = b"atto.scalar-interface.host.v1\0";

#[derive(Debug, Eq, PartialEq)]
struct Signature {
    name: Vec<u8>,
    params: Vec<u8>,
    result: u8,
}
fn name_byte(b: u8, index: usize) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || (index != 0 && b.is_ascii_digit())
}
fn encode(s: &Signature) -> Option<Vec<u8>> {
    if !(1..=64).contains(&s.name.len())
        || s.params.len() > 2
        || s.result > 3
        || !s.name.iter().enumerate().all(|(i, &b)| name_byte(b, i))
        || !s.params.iter().all(|t| (1..=3).contains(t))
    {
        return None;
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&[1, 1, s.name.len() as u8]);
    out.extend_from_slice(&s.name);
    out.push(s.params.len() as u8);
    out.extend_from_slice(&s.params);
    out.push(s.result);
    Some(out)
}
fn decode(b: &[u8]) -> Option<Signature> {
    if !(14..=79).contains(&b.len()) || b.get(..8)? != MAGIC || b[8] != 1 || b[9] != 1 {
        return None;
    }
    let n = usize::from(b[10]);
    if !(1..=64).contains(&n) || b.len() < 13 + n {
        return None;
    }
    let name = &b[11..11 + n];
    if !name.iter().enumerate().all(|(i, &v)| name_byte(v, i)) {
        return None;
    }
    let k = usize::from(b[11 + n]);
    if k > 2 || b.len() != 13 + n + k {
        return None;
    }
    let params = &b[12 + n..12 + n + k];
    let result = b[12 + n + k];
    if !params.iter().all(|t| (1..=3).contains(t)) || result > 3 {
        return None;
    }
    Some(Signature {
        name: name.to_vec(),
        params: params.to_vec(),
        result,
    })
}
fn accepted(b: &[u8]) -> bool {
    if let Some(s) = decode(b) {
        assert_eq!(encode(&s).as_deref(), Some(b));
        true
    } else {
        false
    }
}
fn frame_boundaries() {
    let (mut roundtrips, mut prefixes, mut suffixes, mut headers) = (0, 0, 0, 0);
    for n in 1usize..=64 {
        let name = vec![b'x'; n];
        for a in 0..=3u8 {
            for c in 0..=3u8 {
                if a == 0 && c != 0 {
                    continue;
                }
                let params = if a == 0 {
                    vec![]
                } else if c == 0 {
                    vec![a]
                } else {
                    vec![a, c]
                };
                for result in 0..=3u8 {
                    let s = Signature {
                        name: name.clone(),
                        params: params.clone(),
                        result,
                    };
                    let b = encode(&s).unwrap();
                    assert_eq!(b.len(), 13 + n + params.len());
                    assert_eq!(decode(&b), Some(s));
                    roundtrips += 1;
                    for len in 0..b.len() {
                        assert!(!accepted(&b[..len]));
                        prefixes += 1;
                    }
                    let mut extended = b.clone();
                    extended.push(0);
                    assert!(!accepted(&extended));
                    suffixes += 1;
                }
            }
        }
        for k in 0usize..=2 {
            let b = encode(&Signature {
                name: name.clone(),
                params: vec![1; k],
                result: 2,
            })
            .unwrap();
            for offset in [10, 11 + n] {
                for value in 0..=255u8 {
                    if value == b[offset] {
                        continue;
                    }
                    let mut changed = b.clone();
                    changed[offset] = value;
                    assert!(!accepted(&changed));
                    headers += 1;
                }
            }
        }
    }
    assert_eq!(
        (roundtrips, prefixes, suffixes, headers),
        (3328, 156800, 3328, 97920)
    );
    println!(
        "SCALAR_FRAME_BOUNDARIES_PASS roundtrips={roundtrips} prefixes={prefixes} suffixes={suffixes} headers={headers}"
    );
    let b = encode(&Signature {
        name: vec![b'x'; 64],
        params: vec![1, 2],
        result: 3,
    })
    .unwrap();
    let (mut cases, mut valid) = (0, 0);
    for i in 0..64 {
        for value in 0..=255u8 {
            let mut changed = b.clone();
            changed[11 + i] = value;
            let alpha = (65..=90).contains(&value) || (97..=122).contains(&value);
            let expected = alpha || value == 95 || (i > 0 && (48..=57).contains(&value));
            let decoded = decode(&changed);
            assert_eq!(decoded.is_some(), expected);
            if let Some(s) = decoded {
                assert_eq!(s.name[i], value);
                assert_eq!(encode(&s).as_deref(), Some(changed.as_slice()));
                valid += 1;
            }
            cases += 1;
        }
    }
    assert_eq!((cases, valid), (16384, 4022));
    println!(
        "SCALAR_NAME_ALPHABET_PASS cases={cases} accepted={valid} rejected={}",
        cases - valid
    );
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    frame_boundaries();
    let mut args = std::env::args_os();
    args.next();
    let output = PathBuf::from(args.next().ok_or("output directory required")?);
    assert!(args.next().is_none());
    create_dir_all(&output)?;
    let golden = encode(&Signature {
        name: b"f".to_vec(),
        params: vec![1, 2],
        result: 3,
    })
    .unwrap();
    assert_eq!(&golden, b"ATTOABI1\x01\x01\x01f\x02\x01\x02\x03");
    let mut outcomes = BufWriter::new(File::create(output.join("outcomes.bin"))?);
    let mut count = 0;
    let mut mutations = 0;
    let mut valid = 0;
    let mut prefixes = 0;
    let mut suffixes = 0;
    for a in 0..=3 {
        for c in 0..=3 {
            if a == 0 && c != 0 {
                continue;
            }
            let params = if a == 0 {
                vec![]
            } else if c == 0 {
                vec![a]
            } else {
                vec![a, c]
            };
            for result in 0..=3 {
                let s = Signature {
                    name: b"atto_scalar_probe".to_vec(),
                    params: params.clone(),
                    result,
                };
                let b = encode(&s).unwrap();
                assert_eq!(decode(&b), Some(s));
                let path = output.join(format!("record-{count:02}.bin"));
                std::fs::write(path, &b)?;
                let mut domain_record = DOMAIN.to_vec();
                domain_record.extend_from_slice(&b);
                std::fs::write(output.join(format!("domain-{count:02}.bin")), domain_record)?;
                count += 1;
                for n in 0..b.len() {
                    assert!(!accepted(&b[..n]));
                    prefixes += 1;
                }
                for n in 0..=255u8 {
                    let mut changed = b.clone();
                    changed.push(n);
                    assert!(!accepted(&changed));
                    suffixes += 1;
                }
                for i in 0..b.len() {
                    for n in 0..=255u8 {
                        let mut changed = b.clone();
                        changed[i] = n;
                        let ok = u8::from(accepted(&changed));
                        outcomes.write_all(&[ok])?;
                        mutations += 1;
                        valid += u64::from(ok);
                    }
                }
            }
        }
    }
    outcomes.flush()?;
    let longest = Signature {
        name: vec![b'x'; 64],
        params: vec![1, 3],
        result: 2,
    };
    let b = encode(&longest).unwrap();
    assert_eq!(b.len(), 79);
    assert_eq!(decode(&b), Some(longest));
    assert_eq!(
        (count, mutations, valid, prefixes, suffixes),
        (52, 420864, 56256, 1644, 13312)
    );
    println!(
        "HOST_ONLY signatures={count} mutations={mutations} accepted={valid} prefixes={prefixes} suffixes={suffixes}"
    );
    Ok(())
}
