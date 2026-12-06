use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const CELL: &str = "define class ParityCell as\n  pub let int value = 0;\nend\n";

struct Fixture {
    dir: PathBuf,
    source: PathBuf,
    original: String,
}

impl Fixture {
    fn new(id: &str, extension: &str, source: &str) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().canonicalize().expect("temp dir");
        let dir = root.join(format!("atto-borrow-admission-{}-{n}-{id}", std::process::id()));
        fs::create_dir(&dir).expect("create fixture directory");
        let path = dir.join(format!("{id}.{extension}"));
        fs::write(&path, source).expect("write fixture");
        Self { dir, source: path, original: source.to_owned() }
    }

    fn invoke(&self, mode: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(mode)
            .arg(&self.source)
            .current_dir(&self.dir)
            .output()
            .expect("invoke actual Cranelift CLI")
    }

    fn assert_unmodified_and_no_output(&self) {
        let entries = fs::read_dir(&self.dir)
            .expect("read case directory")
            .map(|e| e.expect("directory entry").path())
            .collect::<Vec<_>>();
        assert_eq!(entries, vec![self.source.clone()], "compiler left output in case directory");
        let metadata = fs::symlink_metadata(&self.source).expect("source metadata");
        assert!(metadata.file_type().is_file(), "source was replaced by symlink or special file");
        assert_eq!(fs::read(&self.source).expect("read source"), self.original.as_bytes(),
            "compiler modified source");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(metadata.nlink(), 1, "source unexpectedly hard-linked");
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn main_body(body: &str) -> String {
    format!("pub fnc main(): int {{\n  let mut ParityCell cell = new ParityCell();\n  {body}\n}}\n")
}

fn writer(formal: &str) -> String {
    format!("fnc change({formal}): void {{\n  cell.value = 42;\n  return;\n}}\n")
}

struct Case {
    id: &'static str,
    source: String,
    extension: &'static str,
    rejected: bool,
}

fn cases() -> Vec<Case> {
    let legacy_read = "borrow ParityCell cell";
    let legacy_mut = "borrow mut ParityCell cell";
    let target_read = "borrow! ParityCell cell";
    let target_mut = "borrow! mut ParityCell cell";

    vec![
        Case {
            id: "legacy-readonly-write",
            source: format!("{CELL}{}{}", writer(legacy_read),
                main_body("change(rt borrow cell); return cell.value;")),
            extension: "ores",
            rejected: true,
        },
        Case {
            id: "legacy-exclusive-write",
            source: format!("{CELL}{}{}", writer(legacy_mut),
                main_body("change(rt borrow mut cell); return cell.value;")),
            extension: "ores",
            rejected: false,
        },
        Case {
            id: "legacy-read-loan-retains-owner",
            source: format!("{CELL}fnc inspect({legacy_read}): int {{ return cell.value; }}\n{}",
                main_body("cell.value = 21; val first: int = inspect(rt borrow cell); return first + cell.value;")),
            extension: "ores",
            rejected: false,
        },
        Case {
            id: "default-readonly-write",
            source: format!("{CELL}{}{}", writer(target_read),
                main_body("change(borrow! cell); return cell.value;")),
            extension: "atto",
            rejected: true,
        },
        Case {
            id: "default-exclusive-write",
            source: format!("{CELL}{}{}", writer(target_mut),
                main_body("change(borrow! mut cell); return cell.value;")),
            extension: "atto",
            rejected: false,
        },
        Case {
            id: "default-read-loan-retains-owner",
            source: format!("{CELL}fnc inspect({target_read}): int {{ return cell.value; }}\n{}",
                main_body("cell.value = 21; val first: int = inspect(borrow! cell); return first + cell.value;")),
            extension: "atto",
            rejected: false,
        },
        Case {
            id: "inferred-writer-bare-call",
            source: format!("{CELL}{}{}", writer("ParityCell cell"),
                main_body("change(cell); return cell.value;")),
            extension: "atto",
            rejected: true,
        },
        Case {
            id: "inferred-writer-mut-call",
            source: format!("{CELL}{}{}", writer("ParityCell cell"),
                main_body("change(mut cell); return cell.value;")),
            extension: "atto",
            rejected: false,
        },
        Case {
            id: "implicit-read-retains-owner",
            source: format!("{CELL}fnc inspect(ParityCell cell): int {{ return cell.value; }}\n{}",
                main_body("cell.value = 21; val first: int = inspect(cell); return first + cell.value;")),
            extension: "atto",
            rejected: false,
        },
    ]
}

fn is_semantic_borrow_rejection(out: &Output) -> bool {
    if out.status.code() != Some(1) || !out.stdout.is_empty() {
        return false;
    }
    let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
    let semantic = [
        "e_mutability",
        "e_borrow_mut_required",
        "e_borrow_conflict",
        "ownership violation",
        "read-only",
        "immutable",
        "shared borrow",
        "mutable borrow",
        "borrow",
    ].iter().any(|needle| stderr.contains(needle));
    let unrelated = [
        "expected expression",
        "expected non-keyword",
        "native_ownership_intrinsic_reserved",
        "cannot be redefined",
        "unknown type",
        "unknown function",
        "unknown identifier",
        "unsupported syntax",
        "syntax error",
        "wrong arity",
        "internal compiler error",
        "panicked at",
        "segmentation fault",
    ].iter().any(|needle| stderr.contains(needle));
    semantic && !unrelated && stderr.contains("orescranelift:")
}

#[test]
fn explicit_and_inferred_borrow_admission_uses_real_cranelift_compiler_and_guest() {
    let all = cases();
    assert_eq!(all.len(), 9);
    let mut rejected = 0usize;
    let mut executed = 0usize;

    for case in all {
        let fixture = Fixture::new(case.id, case.extension, &case.source);
        if case.rejected {
            for mode in ["run", "ir", "emit-object"] {
                let output = fixture.invoke(mode);
                assert!(
                    is_semantic_borrow_rejection(&output),
                    "{} / {mode}: expected semantic borrow denial, status={:?}, stdout={}, stderr={}",
                    case.id, output.status.code(),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                fixture.assert_unmodified_and_no_output();
            }
            rejected += 1;
        } else {
            let output = fixture.invoke("run");
            assert!(output.status.success(), "{}: guest failed; stderr={}",
                case.id, String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout, b"42\n", "{}: wrong guest result", case.id);
            assert!(output.stderr.is_empty(), "{}: unexpected guest diagnostics", case.id);
            fixture.assert_unmodified_and_no_output();
            executed += 1;
        }
    }

    assert_eq!(rejected, 3);
    assert_eq!(executed, 6);
    eprintln!("BORROW_ADMISSION_REAL_CRANELIFT_PASS rejected={rejected} executed={executed} profiles=2");
}
