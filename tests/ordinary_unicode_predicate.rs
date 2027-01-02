//! Real native object and link tests for the ordinary Boolean predicate slice.
#[cfg(target_os = "linux")]
#[test]
fn ordinary_unicode_predicate_links_and_executes() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-bool-predicate-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let driver = dir.join("driver.c");
    let bin = dir.join("guest");
    let compile = |source: &str| {
        fs::write(&src, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap()
    };
    fs::write(&driver, "#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-1;assert(oreslang_scalar_entry(0,0,0,0,&out)==0);assert(out==42);}").unwrap();
    for source in [
        "pub fnc main():int{if ¬false && !!true then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=false; const bool α=¬β; if α then return 42; else return 0; fi}",
        "pub fnc main():int{return (false || true && ¬false) ? 42 : 0;}",
        "pub fnc main():int{if ¬false then return 42; else return Integer.div_trunc(1, 0); fi}",
    ] {
        let out = compile(source);
        assert!(
            out.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::write(&obj, out.stdout).unwrap();
        assert!(
            Command::new("cc")
                .arg(&driver)
                .arg(&obj)
                .arg("-o")
                .arg(&bin)
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(&bin).status().unwrap().success());
    }
    for source in [
        "pub fnc main():int{if ¬1 then return 42; else return 0; fi}",
        "pub fnc main():int{if false && ¬1 then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=1; if β then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=true; if β¬ then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=true; if β ¬eq true then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=true; if β ¬= true then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=true; if β then return β; else return 0; fi}",
        "pub fnc main():int{val bool β=true; const bool β=false; if β then return 42; else return 0; fi}",
        "pub fnc main():int{val bool β=β; if β then return 42; else return 0; fi}",
    ] {
        let out = compile(source);
        assert_eq!(out.status.code(), Some(1), "{source}");
        assert!(out.stdout.is_empty(), "{source} emitted object");
        assert!(!out.stderr.is_empty());
    }
    fs::remove_dir_all(dir).unwrap();
}
