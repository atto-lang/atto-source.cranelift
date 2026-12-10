//! Actual standalone objects from the registered Spin scalar source graph.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn spin_registered_objects_execute_and_reject_without_output() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    let dir = std::env::temp_dir().join(format!("atto-spin-object-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let obj = dir.join("guest.o");
    let exe = dir.join("guest");
    let driver = dir.join("driver.c");
    fs::write(&driver, "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-99;int32_t rc=oreslang_scalar_entry(0,0,0,0,&out);return rc!=0 || out!=0;}\n").unwrap();
    for name in ["alloc-budget-growth-v2", "alloc-budget-growth-monotonic-v6",
                 "html-text-width-v1", "escape-reserve-composition-v7"] {
        let path = format!("tests/fixtures/{name}.atto");
        let out = Command::new(compiler).args(["emit-object", &path]).output().unwrap();
        assert!(out.status.success() && !out.stdout.is_empty(), "{name}: {out:?}");
        fs::write(&obj, out.stdout).unwrap();
        let symbols = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
        assert!(symbols.status.success() && symbols.stdout.is_empty(), "{name}: {symbols:?}");
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc").args(["-std=c11","-Wall","-Wextra","-Werror",opt])
                .arg(&driver).arg(&obj).arg("-o").arg(&exe).output().unwrap();
            assert!(link.status.success(), "{link:?}");
            assert!(Command::new("timeout").arg("15s").arg(&exe).status().unwrap().success(), "{name} {opt}");
        }
    }
    let invalid = dir.join("invalid.atto");
    for source in [
        "import module budget_growth_v2 from \"atto.alloc/budget_growth_v2\";\npub fnc main(): int { return budget_growth_v2.missing(); }\n",
        "import module budget_growth_v2 from \"atto.alloc/budget_growth_v2\";\npub fnc main(): int { return atto_spin_policy_v1_budget_growth_v2_plan(0,0,0,0,0); }\n",
        "import module budget_growth_v2 from \"atto.alloc/budget_growth_v2\";\npub fnc main(): int { return true; }\n",
        "import module budget_growth_v2 from \"atto.alloc/budget_growth_v2\";\npub fnc main(): int { return budget_growth_v2.plan(0); }\n",
        "import helper from \"./helper.atto\";\npub fnc main(): int { return helper(); }\n",
    ] {
        fs::write(&invalid, source).unwrap();
        let out = Command::new(compiler).arg("emit-object").arg(&invalid).output().unwrap();
        assert!(!out.status.success() && out.stdout.is_empty() && !out.stderr.is_empty(), "{source}: {out:?}");
    }
    println!("SPIN_REGISTERED_OBJECT_PASS native=8 denied=5");
}
