//! Candidate source-identical guest test; no native support claim until executed.
use std::{fs, process::Command};
#[test]
fn shared_vrtl_guest_candidate() {
    let dir=std::env::temp_dir().join(format!("atto-vrtl-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self){let _=fs::remove_dir_all(&self.0);} }
    let _cleanup=Cleanup(dir.clone());
    let source=dir.join("guest.atto");
    for (name,fixture,entry) in [
        ("admission",include_str!("fixtures/vrtl-parity/admission.atto"),"vrtl_fixture"),
        ("lifecycle",include_str!("fixtures/vrtl-parity/lifecycle.atto"),"lifecycle_fixture"),
    ] {
        fs::write(&source,format!("{fixture}\npub fnc main(): int {{ return {entry}(); }}\n")).unwrap();
        let output=Command::new(env!("CARGO_BIN_EXE_orescranelift")).arg("run").arg(&source).output().unwrap();
        assert!(output.status.success(),"{name}: {}",String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(),"42","{name}");
        assert!(output.stderr.is_empty(),"{name}: {:?}",output.stderr);
    }
}
