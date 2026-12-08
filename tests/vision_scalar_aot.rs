// Independent bounded vision arithmetic guests: actual AOT objects, not host-only tests.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn bounded_vision_scalar_aot() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    let dir = std::env::temp_dir().join(format!("atto-vision-aot-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    for (mode, guest) in [
        ("budget", "pub fnc main(u:int,n:int,b:int):int{return b<1?0:b>2147483647?0:u<0?0:u>b?0:n<1?0:n<=b-u?1:0;}"),
        ("nms", "pub fnc main(a:int,b:int,i:int,t:int):int{return a<1?0:a>4194304?0:b<1?0:b>4194304?0:i<0?0:i>a?0:i>b?0:t<0?0:t>100?0:i*100>(a+b-i)*t?1:0;}"),
    ] {
        let source = dir.join(format!("{mode}.atto"));
        let object = dir.join(format!("{mode}.o"));
        let harness = dir.join(format!("{mode}.c"));
        let binary = dir.join(mode);
        fs::write(&source, guest).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object").arg(&source).output().unwrap();
        assert!(output.status.success(), "{mode}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(!output.stdout.is_empty(), "no native object");
        fs::write(&object, output.stdout).unwrap();
        fs::write(&harness, include_str!("fixtures/vision_scalar_aot.c")).unwrap();
        let linked = Command::new("cc").args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fsanitize=undefined", "-fno-sanitize-recover=all"])
            .arg(if mode == "budget" { "-DBUDGET" } else { "-DNMS" })
            .arg(&harness).arg(&object).arg("-o").arg(&binary).output().unwrap();
        assert!(linked.status.success(), "{}", String::from_utf8_lossy(&linked.stderr));
        let run = Command::new(&binary).output().unwrap();
        assert!(run.status.success(), "{mode}: {}", String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), if mode == "budget" { "VISION_BUDGET_PASS 2197" } else { "VISION_NMS_PASS 28561" });
    }
}
