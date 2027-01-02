//! Used by build scripts only: writes the table of shared library files that a
//! program can import, `OUT_DIR/shared_units.rs`. atto-source.llvm has a copy.
use std::path::{Path, PathBuf};
use std::{env, fs};

/// `repository` is the folder that holds vendor/atto-stdlib/lock.json. Programs get
/// the original text in vendor/atto-stdlib/upstream, because the repository's own
/// file can be a variant for another compiler.
pub fn write(repository: &Path) {
    let root = repository.canonicalize().expect("repository folder");
    let vendor = root.join("vendor/atto-stdlib");
    let lock = vendor.join("lock.json");
    println!("cargo:rerun-if-changed={}", lock.display());
    let text = fs::read_to_string(&lock).expect("read the shared library lock");
    let mut units = Vec::new();
    for source in text.lines().filter_map(source) {
        let unit = source
            .strip_prefix("stdlib/")
            .and_then(|unit| unit.strip_suffix(".atto"));
        let path = vendor.join("upstream").join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        units.push((unit.expect("a stdlib/*.atto source"), path));
    }
    assert!(!units.is_empty(), "no files in {}", lock.display());
    units.sort();
    let mut table = format!("static SHARED_UNITS: [(&str, &str); {}] = [\n", units.len());
    for (name, path) in units {
        table += &format!("    ({name:?}, include_str!({path:?})),\n");
    }
    table += "];\n";
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("shared_units.rs");
    fs::write(out, table).expect("write the table of shared files");
}

/// The lock has one `"source"` line for each file.
fn source(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("\"source\": \"")?;
    Some(rest.trim_end_matches([',', '"']))
}
