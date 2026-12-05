use orescranelift::frontend::actor_scalar_signature::{Admission, verify};
use std::io::{BufRead, BufReader, Read};

const A: &str = "namespace billing; declare pub actor Worker implements Api;";
const C: &str =
    "namespace billing; define pub contract Api for actor as mtd ping(int mut x, bool y): int; end";
const M: &str =
    "namespace billing; pub mtd (Worker self) ping(int mut a, bool b): int { return true; }";

#[test]
fn metadata_is_not_runtime_authority_and_identity_errors_fail_closed() {
    assert_eq!(verify(A, C, M).unwrap(), Admission::MetadataOnly);
    assert_eq!(
        verify(A, C, &M.replace("int mut a", "int a")).unwrap(),
        Admission::SignatureMismatch
    );
    assert_eq!(
        verify(A, C, &M.replace("int mut a, bool b", "bool b, int mut a")).unwrap(),
        Admission::SignatureMismatch
    );
    for bad in [
        M.replace("namespace billing", "namespace foreign"),
        M.replace("Worker self", "Other self"),
        M.replace("int mut a", "take! int a"),
        M.replace("bool b", "bool a"),
        M.replace("pub mtd", "private mtd"),
        format!("{M} extra"),
        M.replace("return true; }", "return true;"),
    ] {
        assert!(verify(A, C, &bad).is_err(), "{bad}");
    }
    assert!(verify(&A.replace("declare pub", "define pub"), C, M).is_err());
    assert!(verify(A, &C.replace("contract Api", "contract Other"), M).is_err());
    assert!(
        verify(
            A,
            &C.replace("ping", "on_panic"),
            &M.replace("ping", "on_panic")
        )
        .is_err()
    );
    // The narrow witness is not part of the public executable compiler.
    assert!(orescranelift::frontend::parse(&format!("{A}\n{C}\n{M}")).is_err());
}

#[test]
fn finite_ordered_scalar_shapes() {
    let args = ["int", "bool", "int mut", "bool mut"];
    let mut shapes = Vec::new();
    for ret in ["int", "bool", "void"] {
        shapes.push((Vec::new(), ret));
        for a in args {
            shapes.push((vec![a], ret));
            for b in args {
                shapes.push((vec![a, b], ret));
            }
        }
    }
    let fmt = |p: &[&str]| {
        p.iter()
            .enumerate()
            .map(|(i, t)| format!("{t} p{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut accepted = 0;
    let mut rejected = 0;
    for (req, rr) in &shapes {
        let c = format!(
            "namespace billing; define pub contract Api for actor as mtd ping({}): {rr}; end",
            fmt(req)
        );
        for (off, or) in &shapes {
            let m = format!(
                "namespace billing; pub mtd (Worker self) ping({}): {or} {{ return; }}",
                fmt(off)
            );
            let got = verify(A, &c, &m).unwrap();
            if req == off && rr == or {
                assert_eq!(got, Admission::MetadataOnly);
                accepted += 1;
            } else {
                assert_eq!(got, Admission::SignatureMismatch);
                rejected += 1;
            }
        }
    }
    assert_eq!((accepted, rejected), (63, 3906));
    println!("CRANELIFT_ACTOR_SIGNATURE_DIFFERENTIAL cases=3969 accepted=63 rejected=3906");
}

/// External exact corpus must be explicitly selected by CI, never silently skipped.
#[test]
#[ignore = "requires pinned shared corpus frames"]
fn exact_shared_corpus_frames() {
    let path = std::env::var("ATTO_ACTOR_SIGNATURE_FRAMES").expect("exact shared frames path");
    let file = std::fs::File::open(path).unwrap();
    assert!(file.metadata().unwrap().len() <= 16 * 1024 * 1024);
    let mut input = BufReader::new(file);
    let mut line = String::new();
    let mut accepted = 0;
    let mut rejected = 0;
    for i in 0..3969 {
        line.clear();
        assert!(input.read_line(&mut line).unwrap() > 0);
        let parts: Vec<_> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(
            parts[0],
            format!("scalar-signature-{:02}-{:02}", i / 63, i % 63)
        );
        let mut units = Vec::new();
        for len in &parts[2..] {
            let n: usize = len.parse().unwrap();
            assert!((1..=65536).contains(&n));
            let mut bytes = vec![0; n];
            input.read_exact(&mut bytes).unwrap();
            units.push(String::from_utf8(bytes).unwrap());
        }
        let actual = verify(&units[0], &units[1], &units[2]).unwrap();
        match parts[1] {
            "accept_metadata_only" => {
                assert_eq!(actual, Admission::MetadataOnly);
                accepted += 1;
            }
            "reject" => {
                assert_eq!(actual, Admission::SignatureMismatch);
                rejected += 1;
            }
            _ => panic!("invalid expectation"),
        }
    }
    line.clear();
    assert_eq!(input.read_line(&mut line).unwrap(), 0);
    assert_eq!((accepted, rejected), (63, 3906));
    println!(
        "CRANELIFT_ACTOR_SHARED_CORPUS cases=3969 accepted=63 rejected=3906 scope=header_only"
    );
}
