#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn tcp_actor_completions_use_aot_and_hold_stop_until_settlement() {
    use std::{env, fs, path::PathBuf, process::Command};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = env::temp_dir().join(format!("atto-actor-completion-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _scratch = Scratch(dir.clone());
    let dir = dir.canonicalize().unwrap();
    let guest = dir.join("resume.atto");
    let object = dir.join("resume.o");
    let executable = dir.join("actor-completion");
    fs::write(&guest, "pub fnc main(int value):int{return value+1;}\n").unwrap();
    let emitted = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-object")
        .arg(&guest)
        .output()
        .unwrap();
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    assert!(!emitted.stdout.is_empty());
    fs::write(&object, emitted.stdout).unwrap();
    let driver =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("verification/actor-completion/driver.rs");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = Command::new(rustc)
        .args(["--edition=2024", "-C", "opt-level=2", "-C"])
        .arg(format!("link-arg={}", object.display()))
        .arg(driver)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let executed = Command::new(executable).output().unwrap();
    assert!(
        executed.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&executed.stdout),
        String::from_utf8_lossy(&executed.stderr),
    );
    let receipt = String::from_utf8(executed.stdout).unwrap();
    assert_eq!(
        receipt.lines().collect::<Vec<_>>(),
        [
            "ATTO_CRANELIFT_AOT_TCP_COMPLETION_PASS",
            "ATTO_CRANELIFT_SUPERVISOR_TERMINAL_PASS",
            "ATTO_CRANELIFT_SHUTDOWN_DEBT_PASS",
        ]
    );
    print!("{receipt}");
}
