use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const CLASS: &str = "define class ParityCell as\n  pub let int value = 0;\nend\n";

struct Fixture {
    dir: PathBuf,
    source: PathBuf,
    original: String,
}

impl Fixture {
    fn new(id: &str, extension: &str, source: &str) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().canonicalize().expect("temp directory");
        let dir = root.join(format!(
            "atto-stage0-borrow-{id}-{}-{n}",
            std::process::id()
        ));
        fs::create_dir(&dir).expect("create isolated fixture directory");
        let path = dir.join(format!("{id}.{extension}"));
        fs::write(&path, source).expect("write source fixture");
        Self {
            dir,
            source: path,
            original: source.to_owned(),
        }
    }

    fn invoke(&self, mode: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(mode)
            .arg(&self.source)
            .current_dir(&self.dir)
            .output()
            .expect("invoke real Cranelift CLI")
    }

    fn assert_source_only_and_unchanged(&self) {
        let mut entries = fs::read_dir(&self.dir)
            .expect("read fixture directory")
            .map(|entry| entry.expect("read directory entry").path())
            .collect::<Vec<_>>();
        entries.sort();
        assert_eq!(
            entries,
            vec![self.source.clone()],
            "compiler left case-local artifacts"
        );
        let metadata = fs::symlink_metadata(&self.source).expect("source metadata");
        assert!(
            metadata.file_type().is_file(),
            "source became a symlink or special file"
        );
        assert_eq!(
            fs::read(&self.source).expect("read original source"),
            self.original.as_bytes(),
            "compiler modified source"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(metadata.nlink(), 1, "unexpected hard link created");
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn assert_stage0_fails_closed(id: &str, source: &str) {
    let fixture = Fixture::new(id, "atto", source);
    for mode in ["run", "ir", "emit-object"] {
        let output = fixture.invoke(mode);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{id}/{mode}: unsupported class syntax was admitted; stdout={}, stderr={stderr}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(
            output.stdout.is_empty(),
            "{id}/{mode}: compiler emitted output"
        );
        assert!(
            stderr.contains("DECL_KIND_UNSUPPORTED"),
            "{id}/{mode}: rejection was not the documented stage-0 capability boundary: {stderr}"
        );
        assert!(
            stderr.contains("stage-0") && stderr.contains("scalar fnc main"),
            "{id}/{mode}: diagnostic did not explain the capability boundary: {stderr}"
        );
        assert!(
            !stderr.contains("panicked at"),
            "{id}/{mode}: compiler panicked: {stderr}"
        );
        fixture.assert_source_only_and_unchanged();
    }
}

#[test]
fn stage0_fails_closed_on_class_borrow_fixtures_and_keeps_scalar_guest() {
    let fixtures = [
        (
            "explicit-shared",
            format!(
                "{CLASS}fnc inspect(borrow ParityCell cell): int {{ return 42; }}\npub fnc main(): int {{ return inspect(rt borrow cell); }}\n"
            ),
        ),
        (
            "explicit-exclusive",
            format!(
                "{CLASS}fnc change(borrow mut ParityCell cell): int {{ return 42; }}\npub fnc main(): int {{ return change(rt borrow mut cell); }}\n"
            ),
        ),
        (
            "inferred-borrow",
            format!(
                "{CLASS}fnc inspect(ParityCell cell): int {{ return 42; }}\npub fnc main(): int {{ let mut ParityCell cell = new ParityCell(); return inspect(cell); }}\n"
            ),
        ),
    ];
    for (id, source) in fixtures {
        assert_stage0_fails_closed(id, &source);
    }

    let scalar = "pub fnc main(): int { return 42; }\n";
    let fixture = Fixture::new("scalar-control", "atto", scalar);
    let output = fixture.invoke("run");
    assert!(
        output.status.success(),
        "scalar stage-0 control failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"42\n");
    assert!(output.stderr.is_empty());
    fixture.assert_source_only_and_unchanged();
    eprintln!("CRANELIFT_STAGE0_BORROW_FAIL_CLOSED_PASS denied=3 modes=3 scalar_guest=42");
}
