//! Stage-0 capability observation, explicitly not typed borrow parity.
use std::{fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn spin_callback_corpus_stage0_capability_boundary() {
    let cases = [
        (
            "local-callback-suspension",
            include_str!("fixtures/spin-callback-loan-v1/local-callback-suspension.atto"),
        ),
        (
            "direct-callback-execution",
            include_str!("fixtures/spin-callback-loan-v1/direct-callback-execution.atto"),
        ),
        (
            "stored-signature-characterization",
            include_str!("fixtures/spin-callback-loan-v1/stored-signature-characterization.atto"),
        ),
        (
            "nested-loan-storage",
            include_str!("fixtures/spin-callback-loan-v1/nested-loan-storage.atto"),
        ),
        (
            "captured-loan",
            include_str!("fixtures/spin-callback-loan-v1/captured-loan.atto"),
        ),
    ];
    let root = std::env::temp_dir().canonicalize().expect("temp root");
    let dir = root.join(format!(
        "atto-spin-callback-baseline-{}",
        std::process::id()
    ));
    fs::create_dir(&dir).expect("create fresh isolated test directory");
    let scratch = Scratch(dir);
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let mut observations = 0;
    let mut mismatches = Vec::new();
    for (id, source) in cases {
        let case_dir = scratch.0.join(id);
        fs::create_dir(&case_dir).unwrap();
        let input = case_dir.join("fixture.atto");
        fs::write(&input, source).unwrap();
        for mode in ["run", "ir", "emit-object"] {
            let output = Command::new(compiler)
                .arg(mode)
                .arg(&input)
                .current_dir(&case_dir)
                .output()
                .expect("actual compiler invocation");
            let stderr = String::from_utf8_lossy(&output.stderr);
            let untouched = fs::read(&input).unwrap() == source.as_bytes()
                && fs::symlink_metadata(&input).unwrap().file_type().is_file()
                && fs::read_dir(&case_dir).unwrap().count() == 1;
            let baseline = output.status.code() == Some(1)
                && output.stdout.is_empty()
                && untouched
                && stderr.contains("DECL_KIND_UNSUPPORTED")
                && stderr.contains("stage-0")
                && stderr.contains("scalar fnc main")
                && !stderr.contains("panicked at");
            if baseline {
                println!("SPIN_CRANELIFT_CAPABILITY_ONLY|{id}|{mode}|UNSUPPORTED_CLASS");
                observations += 1;
            } else {
                mismatches.push(format!("{id}/{mode}: baseline changed; status={:?}; clean={untouched}; stdout_bytes={}; stderr={stderr}",
                    output.status.code(), output.stdout.len()));
            }
        }
    }
    // Actual supported scalar JIT guest is a positive toolchain control, not
    // evidence for the five shared class/callable fixtures.
    let scalar = scratch.0.join("scalar.atto");
    fs::write(&scalar, "pub fnc main(): int { return 42; }\n").unwrap();
    let output = Command::new(compiler)
        .arg("run")
        .arg(&scalar)
        .current_dir(&scratch.0)
        .output()
        .expect("scalar guest");
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b"42\n");
    assert!(output.stderr.is_empty());
    println!("SPIN_CRANELIFT_SCALAR_CONTROL|42");
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(observations, 15);
    println!("SPIN_CRANELIFT_STAGE0_BASELINE_ONLY|observations=15|shared_guest_qualification=NO");
}
