//! Standalone trusted-host candidate. Routing only; digest equality is not identity or authority.
pub fn shard_index_v1(digest: &[u8], count: u32) -> Option<u32> {
    if digest.len() != 32 || count == 0 || count > i32::MAX as u32 {
        return None;
    }
    let mut residue = 0u64;
    for &octet in digest {
        residue = (residue * 256 + u64::from(octet)) % u64::from(count);
    }
    Some(residue as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    const COUNTS: [u32; 12] = [1,2,3,7,255,256,257,1024,65535,65536,1073741825,2147483647];
    // Canonical conformance corpus Git blob e2d4808a399311237828e7ab5f4e9463894a50c8
    const VECTORS: [(&str,[u32;12]); 13] = [
        ("b2dbb6759eda51e096106dd0a0c9b87b29ba03d9df9008650152674bdd5f3498", [0,0,2,3,152,152,10,152,18257,13464,571978862,523057409]),
        ("1a4e6991224f7939e602c91c0113550acedf6bb441a1209171cf3a7343da458e", [0,0,2,0,14,142,32,398,63254,17806,70550189,832185774]),
        ("3588df01b187f32728f05d87036dc448ff243fd17b5c9594637c67e25fd5c964", [0,0,0,3,51,100,156,356,19431,51556,845018986,146222671]),
        ("5db6a92294e8f188daaae2f0b055b893036d70071bdc6ffdb15fcde8e55bfbe5", [0,1,1,6,187,229,149,997,5032,64485,289724607,1128379147]),
        ("ebb534b26c900b0bddb9f4df0b25588c91eb622eeb0159ec44818a9bf03e6699", [0,1,1,0,121,153,31,665,11596,26265,75460101,483604157]),
        ("d1183e38e75d7e80bc9bc06f5f4eda88cfafbcdec52ff6da2838557428da6ef2", [0,0,0,3,174,242,155,754,35364,28402,389856624,2003652645]),
        ("ea414da43c09a49b26b08175733defaed92f14260d5f8c01bdf231a63716b890", [0,0,2,0,29,144,10,144,35219,47248,206376774,1592856705]),
        ("5c74527f74cd1c57bab1edffb2f93657f65592f313a44fda02ccf96fe275e927", [0,1,1,5,67,39,54,295,34492,59687,717658202,1552887426]),
        ("fb9960999dcf996d1bba02d7a397f2daf5c27ec7e40a6fcda2c41ffe4124b8b2", [0,0,2,5,62,178,164,178,52592,47282,393504227,910221273]),
        ("a21ee2e9d7b9b1326c344ced8c71f16f88adacd8aefcefdc4b2a97b27ff409b4", [0,0,0,1,99,180,88,436,34269,2484,449085134,1664144930]),
        ("0000000000000000000000000000000000000000000000000000000000000000", [0,0,0,0,0,0,0,0,0,0,0,0]),
        ("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", [0,1,0,1,0,255,0,1023,0,65535,65535,255]),
        ("8000000000000000000000000000000000000000000000000000000000000000", [0,0,2,1,128,0,129,0,32768,0,32768,128]),
    ];
    fn oracle(digest: &[u8], n: u32) -> u32 {
        let mut r = 0u64;
        for &b in digest {
            for bit in (0..8).rev() {
                r = (r * 2 + u64::from((b >> bit) & 1)) % u64::from(n);
            }
        }
        r as u32
    }
    #[test]
    fn golden() {
        for (hex, expected) in VECTORS {
            let mut digest = [0u8;32];
            for (i,b) in digest.iter_mut().enumerate() {
                *b = u8::from_str_radix(&hex[i*2..i*2+2],16).unwrap();
            }
            for (i,n) in COUNTS.into_iter().enumerate() {
                assert_eq!(shard_index_v1(&digest,n),Some(expected[i]));
                assert_eq!(oracle(&digest,n),expected[i]);
            }
        }
    }
    #[test]
    fn differential() {
        let mut state = 0x76cfaeb1u32;
        let mut next = || {state=state.wrapping_mul(1664525).wrapping_add(1013904223);state};
        for _ in 0..100_000 {
            let mut digest = [0u8;32];
            for b in &mut digest {*b=(next()>>24) as u8;}
            let n = 1 + next() % (i32::MAX as u32);
            let actual = shard_index_v1(&digest,n).unwrap();
            assert_eq!(actual,oracle(&digest,n));
            assert!(actual<n);
        }
    }
    #[test]
    fn invalid() {
        assert_eq!(shard_index_v1(&[],1),None);
        assert_eq!(shard_index_v1(&[0;31],1),None);
        assert_eq!(shard_index_v1(&[0;33],1),None);
        assert_eq!(shard_index_v1(&[0;32],0),None);
        assert_eq!(shard_index_v1(&[0;32],2147483648),None);
        assert_eq!(shard_index_v1(&[0;32],u32::MAX),None);
    }
}
