// Exact shared readonly guest boundary runner, using only Rust std.
// Port of the prior 16-case matrix; no change to guest admission.
use std::{env, fs, path::{Path, PathBuf}, process::{Command, Output}, time::{SystemTime, UNIX_EPOCH}};

const SOURCE: &str = "// atto-ownership: borrow-default-v1\ndefine class Parcel as pub let int padding = 99; pub let int value = 21; end\nfnc get(Parcel p): int { return p.value; }\nfnc forward(Parcel p): int { return get(p); }\npub fnc main(): int { let p = new Parcel(); return forward(p) + get(p); }\n";
fn shape(n: usize) -> String {
    let fields = (0..n).map(|i| format!("pub let int f{i} = 6;")).collect::<Vec<_>>().join(" ");
    let helpers = (1..8).map(|i| format!("fnc h{i}(Parcel p): int {{ return h{}(p); }}", i-1)).collect::<Vec<_>>().join(" ");
    let calls = [0,1,2,3,4,5,7].iter().map(|i| format!("h{i}(p)")).collect::<Vec<_>>().join(" + ");
    format!("// atto-ownership: borrow-default-v1\ndefine class Parcel as {fields} end\nfnc h0(Parcel p): int {{ return p.f0; }} {helpers}\npub fnc main(): int {{ let p = new Parcel(); return {calls}; }}\n")
}
fn cases() -> Vec<(&'static str, String, bool)> {
    let s = SOURCE;
    vec![
        ("ordinary", s.into(), true),
        ("maximum-fields-helpers", shape(8), true),
        ("maximum-calls", shape(8).replace("return h0(p) +", "return h0(p) - h0(p) +").replace("f0 = 6", "f0 = 7"), true),
        ("last-field", shape(8).replace("p.f0", "p.f7"), true),
        ("ordered-subtraction", s.replace("padding = 99", "padding = 63").replace("return forward(p) + get(p);", "return forward(p) - get(p);").replace("return get(p);", "return p.padding;"), true),
        ("nineteen-digits", s.replace("value = 21", "value = 0000000000000000021"), true),
        ("twenty-digits", s.replace("value = 21", "value = 00000000000000000021"), false),
        ("nine-fields", shape(9), false),
        ("nine-helpers", shape(8).replace("pub fnc main", "fnc h8(Parcel p): int { return h7(p); } pub fnc main"), false),
        ("nine-calls", shape(8).replace("return h0(p) +", "return h0(p) + h0(p) + h0(p) +"), false),
        ("del-comment", format!("{s}//\u{7f}\n"), false),
        ("unicode-comment", format!("{s}// é\n"), false),
        ("overflow-literal", s.replace("value = 21", "value = 9223372036854775808"), false),
        ("mutation", s.replace("return p.value;", "p.value = 1; return p.value;"), false),
        ("missing-field", s.replace("p.value", "p.unknown"), false),
        ("recursive", s.replace("return get(p);", "return forward(p);"), false),
    ]
}
struct Scratch(PathBuf);
impl Drop for Scratch { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
fn checked(out: Output, context: &str) {
    assert!(out.status.success(), "{context}: {}", String::from_utf8_lossy(&out.stderr));
}
// Require a compiler diagnostic, not a crash, missing executable or wrapper failure.
fn clean_rejection(code: Option<i32>, stdout: &[u8], stderr: &[u8], backend: &str) -> bool {
    if !code.is_some_and(|c| (1..126).contains(&c)) || !stdout.is_empty() ||
       stderr.is_empty() || stderr.len() > 65536 { return false; }
    let Ok(message) = std::str::from_utf8(stderr) else { return false; };
    let lower = message.to_ascii_lowercase();
    if lower.trim().is_empty() || ["segmentation fault", "internal compiler error", "stack overflow",
        "panicked at", "traceback", "assertion failed", "core dumped"].iter().any(|s| lower.contains(s)) {
        return false;
    }
    // Exact JS rejection category is known; native diagnostics retain their
    // existing clean-rejection profile until separately qualified.
    backend != "js" || message.contains("E_NATIVE_READONLY:")
}
// Rejection must leave no directory entry, even an empty file.
fn artifact_absent(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}
// Native-only allocation evidence; O0/O2 applies to the C harness,
// not to the already-emitted Forge assembly or Cranelift object.
const WRAP: &str = "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=aligned_alloc,--wrap=free";
fn measure_native(backend: &str, artifact: &Path, dir: &Path, name: &str) {
    let host = dir.join("measurement.c");
    let adapter = dir.join("adapter.c");
    let exe = dir.join("measured-guest");
    fs::write(&host, include_str!("readonly_allocation_harness.c")).expect("write measurement harness");
    let source = match backend {
        "forge" => "#include <stdint.h>\nextern int64_t oresforge_entry(void);\nint atto_readonly_guest(void){return oresforge_entry()==42?42:0;}\n",
        "cranelift" => "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint atto_readonly_guest(void){int64_t o=0;return oreslang_scalar_entry(0,0,0,0,&o)==0&&o==42?42:0;}\n",
        _ => panic!("native backend required"),
    };
    fs::write(&adapter, source).expect("write native ABI adapter");
    for opt in ["-O0", "-O2"] {
        checked(Command::new("clang").args(["-std=c11","-Wall","-Wextra","-Werror",opt,"-fno-builtin"])
            .arg(&host).arg(&adapter).arg(artifact).arg(WRAP).arg("-o").arg(&exe)
            .output().expect("link measured native guest"), name);
        let result = Command::new(&exe).arg("42").output().expect("execute measured native guest");
        assert!(result.status.success(), "{name} {opt}: measurement failed: {}", String::from_utf8_lossy(&result.stdout));
        assert_eq!(result.stdout, b"READONLY_ALLOC calls=100000 checksum=4200000 alloc=0 free=0\n");
        assert!(result.stderr.is_empty());
        println!("{backend}|{name}|{opt}|READONLY_ALLOC calls=100000 checksum=4200000 alloc=0 free=0");
    }
}
fn allocation_control(dir: &Path) {
    let host = dir.join("measurement.c");
    fs::write(&host, include_str!("readonly_allocation_harness.c")).expect("write measurement harness");
    let control = dir.join("allocation-control.c");
    fs::write(&control, "#include <stdlib.h>\nint atto_readonly_guest(void){void*p=malloc(8);if(!p)abort();free(p);return 42;}\n").expect("write control");
    let exe = dir.join("allocation-control");
    for opt in ["-O0","-O2"] {
        checked(Command::new("clang").args(["-std=c11","-Wall","-Wextra","-Werror",opt,"-fno-builtin"])
            .arg(&host).arg(&control).arg(WRAP).arg("-o").arg(&exe).output().expect("link control"), "allocation control");
        let result = Command::new(&exe).arg("42").output().expect("execute control");
        assert_eq!(result.status.code(), Some(3));
        assert_eq!(result.stdout, b"READONLY_ALLOC calls=100000 checksum=4200000 alloc=100000 free=100000\n");
        assert!(result.stderr.is_empty());
        println!("allocation-control|{opt}|EXPECTED_ALLOCATION");
    }
}
fn run(backend: &str, compiler: &Path, dir: &Path) {
    if backend != "js" { allocation_control(dir); }
    for (name, source, accepted) in cases() {
        let input = dir.join(format!("{name}.atto"));
        fs::write(&input, source).expect("write source");
        let (mut command, out) = match backend {
            "js" => {
                let out = dir.join(format!("{name}.mjs"));
                let mut cmd = Command::new("node");
                cmd.arg(compiler).arg("--readonly-reference-v1").arg(&input).arg(format!("--out={}",out.display()));
                (cmd, out)
            }
            "forge" => {
                let mut cmd = Command::new(compiler);
                cmd.args(["emit-readonly-asm","x86_64"]).arg(&input);
                (cmd, dir.join(format!("{name}.s")))
            }
            "cranelift" => {
                let mut cmd = Command::new(compiler);
                cmd.arg("emit-object").arg(&input);
                (cmd, dir.join(format!("{name}.o")))
            }
            _ => panic!("unsupported backend"),
        };
        let result = command.output().expect("execute compiler");
        if !accepted {
            assert!(clean_rejection(result.status.code(), &result.stdout, &result.stderr, backend), "{name}: expected ordinary compiler rejection, got {:?}: {}", result.status.code(), String::from_utf8_lossy(&result.stderr));
            assert!(artifact_absent(&out).expect("inspect rejected output"),
                "{name}: rejected source published an output entry");
        } else {
            assert!(result.status.success(), "{name}: {}", String::from_utf8_lossy(&result.stderr));
            if backend == "js" {
                checked(Command::new("node").args(["--input-type=module", "-e", "const m=await import(process.argv[1]);if(m.main()!==42n)process.exit(1)"]).arg(&out).output().expect("execute ESM"), name);
            } else {
                assert!(!result.stdout.is_empty(), "{name}: successful native compiler emitted no artifact");
                fs::write(&out, result.stdout).expect("write native artifact");
                let host = dir.join("host.c");
                let source = if backend == "forge" {
                    "#include <stdint.h>\nextern int64_t oresforge_entry(void);int main(void){return oresforge_entry()!=42;}\n"
                } else {
                    "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);int main(void){int64_t o=0;return oreslang_scalar_entry(0,0,0,0,&o)!=0||o!=42;}\n"
                };
                fs::write(&host, source).expect("write native harness");
                let exe = dir.join("guest");
                checked(Command::new("clang").arg(&out).arg(&host).arg("-o").arg(&exe).output().expect("link guest"), name);
                checked(Command::new(&exe).output().expect("run guest"), name);
                measure_native(backend, &out, dir, name);
            }
        }
        println!("{backend}|{name}|{}", if accepted {"GUEST_PASS"} else {"EXPECTED_REJECT"});
    }
}
fn main() {
    let args: Vec<_> = env::args_os().collect();
    assert_eq!(args.len(), 3, "usage: runner js|forge|cranelift compiler");
    let backend = args[1].to_str().expect("backend UTF-8");
    assert!(matches!(backend, "js" | "forge" | "cranelift"));
    let compiler = fs::canonicalize(&args[2]).expect("compiler");
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_nanos();
    let dir = env::temp_dir().join(format!("atto-readonly-{}-{nonce}", std::process::id()));
    // Exclusive creation: never overwrite or adopt an existing scratch directory.
    fs::create_dir(&dir).expect("exclusive scratch directory");
    let scratch = Scratch(dir);
    run(backend, &compiler, &scratch.0);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejection_oracle_denies_crashes_and_unrelated_js_diagnostics() {
        let expected = b"error: E_NATIVE_READONLY: unsupported closed class reference profile";
        assert!(clean_rejection(Some(1), b"", expected, "js"));
        for status in [None, Some(0), Some(126), Some(127), Some(139), Some(255)] {
            assert!(!clean_rejection(status, b"", expected, "js"));
        }
        for message in [b"".as_slice(), b"   ", b"cannot find module", b"E_NATIVE_READONLY: segmentation fault", b"E_NATIVE_READONLY: internal compiler error"] {
            assert!(!clean_rejection(Some(1), b"", message, "js"));
        }
        assert!(!clean_rejection(Some(1), b"partial artifact", expected, "js"));
        assert!(clean_rejection(Some(1), b"", b"unsupported readonly source", "forge"));
    }
    #[test]
    fn rejected_artifact_contract_distinguishes_absence_from_empty_output() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_nanos();
        let dir = env::temp_dir().join(format!("atto-readonly-oracle-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).expect("exclusive scratch directory");
        let scratch = Scratch(dir);
        let out = scratch.0.join("output");
        assert!(artifact_absent(&out).unwrap());
        fs::write(&out, []).unwrap();
        assert!(!artifact_absent(&out).unwrap());
        fs::write(&out, b"artifact").unwrap();
        assert!(!artifact_absent(&out).unwrap());
        fs::remove_file(&out).unwrap();
        fs::create_dir(&out).unwrap();
        assert!(!artifact_absent(&out).unwrap());
        fs::remove_dir(&out).unwrap();
        assert!(artifact_absent(&out).unwrap());
    }
    #[test]
    fn exact_closed_matrix() {
        let c = cases();
        assert_eq!(c.len(), 16);
        assert_eq!(c.iter().filter(|x| x.2).count(), 6);
        assert_eq!(c.iter().map(|x| x.0).collect::<std::collections::BTreeSet<_>>().len(), 16);
        assert!(c.iter().find(|x| x.0 == "del-comment").unwrap().1.contains('\u{7f}'));
        assert!(c.iter().find(|x| x.0 == "unicode-comment").unwrap().1.contains('é'));
    }
}
