//! Native named-actual closed-object qualification. No tuple admission.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn named_actual_aot_preserves_slots_and_first_error() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-named-aot-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("guest.atto");
    let object = dir.join("guest.o");
    let host = dir.join("host.c");
    let exe = dir.join("guest");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let emit = |s: &str| {
        fs::write(&source, s).unwrap();
        Command::new(compiler)
            .arg("emit-object")
            .arg(&source)
            .output()
            .unwrap()
    };
    let header = "fnc over(int n):int{return n+1;} fnc div(int n):int{return Integer.div_trunc(42, n);} fnc pair(int a,int b):int{return a*10+b;} ";
    for (args, status, value) in [
        ("b:2,a:4", 0, 42),
        ("4,b:2", 0, 42),
        ("b:div(0),a:over(9223372036854775807)", 2, -99),
        ("a:over(9223372036854775807),b:div(0)", 1, -99),
        ("b:over(9223372036854775807),a:div(0)", 1, -99),
        ("a:div(0),b:over(9223372036854775807)", 2, -99),
    ] {
        let out = emit(&format!(
            "{header} pub fnc main():int{{return pair({args});}}"
        ));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::write(&object, out.stdout).unwrap();
        fs::write(&host,format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=-99;int32_t s=oreslang_scalar_entry(0,0,0,0,&out);return s!={status} || out!={value};}}\n")).unwrap();
        for opt in ["-O0", "-O2"] {
            let linked = Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
                .arg(&host)
                .arg(&object)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(linked.status.success(), "{linked:?}");
            assert!(
                Command::new(&exe).status().unwrap().success(),
                "{args} {opt}"
            );
        }
    }
    for bad in ["a:1,a:2", "b:2,4", "a:true,b:2", "a:1,c:2", "a:1"] {
        let out = emit(&format!(
            "{header} pub fnc main():int{{return pair({bad});}}"
        ));
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
    let tuple = emit("pub fnc main():int { return (5,8) |> |(a,b)| -> a+b; }");
    assert_eq!(tuple.status.code(), Some(1));
    assert!(tuple.stdout.is_empty());
    assert!(String::from_utf8_lossy(&tuple.stderr).contains("E_LINK_MODE_UNSUPPORTED"));
}
