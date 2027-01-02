//! Standalone tests against a prebuilt nominal compiler and the shared C runtime.
//!
//! rustc --edition=2021 -Dwarnings tests/native_named_calls/main.rs -o /tmp/named-calls
//! /tmp/named-calls llvm /path/to/atto-llvm /path/to/oreslang/runtime /path/to/clang
//! /tmp/named-calls cranelift /path/to/orescranelift /path/to/oreslang/runtime /path/to/clang

mod cases;
mod registry;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Runner {
    llvm: bool,
    compiler: PathBuf,
    clang: PathBuf,
    work: Scratch,
}

fn run(command: &mut Command) -> Output {
    command
        .output()
        .unwrap_or_else(|e| panic!("{command:?}: {e}"))
}

fn success(case: &str, output: &Output) {
    assert!(
        output.status.success(),
        "{case}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

impl Runner {
    fn prepare(&self, runtime: &Path) {
        let bridge = self.work.0.join("bridge.c");
        fs::write(
            &bridge,
            r#"#include <stdint.h>
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t result = -1;
    return oreslang_nominal_entry_v1(&result) == 0 && result == 42 ? 0 : 1;
}
"#,
        )
        .unwrap();
        for level in ["-O0", "-O2"] {
            let directory = self.work.0.join(level);
            fs::create_dir(&directory).unwrap();
            success(
                "runtime",
                &run(Command::new(&self.clang)
                    .current_dir(&directory)
                    .args([level, "-pthread", "-I"])
                    .arg(runtime.parent().unwrap().parent().unwrap())
                    .arg("-c")
                    .arg(&bridge)
                    .arg(runtime.join("NativeRecordRegion.c"))
                    .arg(runtime.join("NativeIntArrayRegion.c"))
                    .arg(runtime.join("NativeStringRegion.c"))),
            );
        }
    }

    fn compile(&self, name: &str, source: &str, rejection: Option<&str>) -> Vec<u8> {
        // Both sides of an artifact comparison use the same embedded filename.
        let input = self.work.0.join("guest.atto");
        let ir = input.with_extension("ll");
        if ir.exists() {
            fs::remove_file(&ir).unwrap();
        }
        fs::write(&input, source).unwrap();
        let check = run(Command::new(&self.compiler)
            .arg(if self.llvm {
                "--check-nominal-source-v1"
            } else {
                "check-nominal-source-v1"
            })
            .arg(&input));
        let emit = if self.llvm {
            run(Command::new(&self.compiler)
                .arg("--emit-nominal-llvm-v1")
                .arg(&input)
                .arg("-o")
                .arg(&ir))
        } else {
            run(Command::new(&self.compiler)
                .arg("emit-hosted-nominal-object-v1")
                .arg(&input))
        };
        if let Some(diagnostic) = rejection {
            for output in [&check, &emit] {
                let text = String::from_utf8_lossy(&output.stderr);
                assert!(
                    output.status.code().is_some_and(|code| code != 0)
                        && !text.is_empty()
                        && !text.contains("panicked")
                        && text.contains(diagnostic),
                    "{name}: expected rejection {diagnostic}, got {} {text}",
                    output.status
                );
            }
            assert!(
                emit.stdout.is_empty() && !ir.exists(),
                "{name}: published rejected program"
            );
            return vec![];
        }
        success(name, &check);
        success(name, &emit);
        let bytes = if self.llvm {
            fs::read(ir).unwrap()
        } else {
            emit.stdout
        };
        assert!(!bytes.is_empty(), "{name}: empty artifact");
        bytes
    }

    fn guest(&self, name: &str, source: &str) {
        let bytes = self.compile(name, source, None);
        let artifact = self
            .work
            .0
            .join(if self.llvm { "code.ll" } else { "code.o" });
        fs::write(&artifact, bytes).unwrap();
        for level in ["-O0", "-O2"] {
            let directory = self.work.0.join(level);
            let exe = directory.join(name);
            success(
                name,
                &run(Command::new(&self.clang)
                    .current_dir(&directory)
                    .args([level, "-pthread"])
                    .arg(&artifact)
                    .args([
                        "bridge.o",
                        "NativeRecordRegion.o",
                        "NativeIntArrayRegion.o",
                        "NativeStringRegion.o",
                    ])
                    .arg("-o")
                    .arg(&exe)),
            );
            let output = run(&mut Command::new(&exe));
            success(name, &output);
            assert!(
                output.stdout.is_empty() && output.stderr.is_empty(),
                "{name}: unexpected output"
            );
        }
    }
}

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    assert_eq!(args.len(), 4, "expected backend compiler runtime clang");
    let llvm = match args[0].to_str() {
        Some("llvm") => true,
        Some("cranelift") => false,
        _ => panic!("expected llvm or cranelift"),
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("named-calls-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let runner = Runner {
        llvm,
        compiler: PathBuf::from(&args[1]).canonicalize().unwrap(),
        clang: PathBuf::from(&args[3]).canonicalize().unwrap(),
        work: Scratch(path),
    };
    registry::check(&runner);
    runner.prepare(&PathBuf::from(&args[2]).canonicalize().unwrap());
    cases::run(&runner);
}
