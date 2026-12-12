// Standalone, dependency-free census of the actual compiler metadata encoder.
#[path = "../src/incremental_declaration_id.rs"]
mod incremental_declaration_id;
use incremental_declaration_id::DeclId;
use std::{
    collections::HashSet,
    io::{self, Write},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pa = format!("p_{}", "a".repeat(64));
    let pb = format!("p_{}", "b".repeat(64));
    let paths: [&[&str]; 4] = [&[], &["a"], &["a", "bc"], &["ab", "c"]];
    let overloads: [&[&str]; 4] = [&[], &["int"], &["x", "yz"], &["xy", "z"]];
    let mut seen = HashSet::new();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for pkg in ["workspace:shop", pa.as_str(), pb.as_str()] {
        for (scope_kind, scope) in [
            ("namespace", "a"),
            ("namespace", "a.b"),
            ("file", "a.atto"),
            ("file", "a/b.atto"),
        ] {
            for enclosing in paths {
                for kind in [
                    "function",
                    "method",
                    "constructor",
                    "type",
                    "field",
                    "actor",
                    "constant",
                ] {
                    for name in ["f", "ab", "a:b", "é", "e\u{0301}"] {
                        for overload in overloads {
                            let bytes = DeclId {
                                package_instance: pkg,
                                scope_kind,
                                scope,
                                enclosing,
                                kind,
                                name,
                                overload,
                            }
                            .canonical()?;
                            assert!(seen.insert(bytes.clone()));
                            out.write_all(&(bytes.len() as u32).to_be_bytes())?;
                            out.write_all(&bytes)?;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(seen.len(), 6720);
    out.flush()?;
    eprintln!("DECL_ID_CENSUS=6720");
    Ok(())
}
