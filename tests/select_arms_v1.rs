//! The shared select-arms corpus through the command line: rejections match
//! byte for byte and every accepted program runs as native code.
use std::process::Command;

#[test]
fn corpus() {
    let text = include_str!("select_arms_v1/corpus.txt");
    let dir =
        std::env::temp_dir().join(format!("atto-cranelift-select-arms-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let (mut ran, mut rejected) = (0, 0);
    for record in text.split("=== ").skip(1) {
        let (name, rest) = record.split_once("\n--- ").unwrap();
        let (expect, rest) = rest.split_once('\n').unwrap();
        let (source, output) = rest.split_once("--- output\n").unwrap();
        let path = dir.join(format!("{name}.atto"));
        std::fs::write(&path, source).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .args(["--select-arms-v1", "run"])
            .arg(&path)
            .output()
            .unwrap();
        let (stdout, stderr) = (
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr),
        );
        if let Some(value) = expect.strip_prefix("result ") {
            assert!(run.status.success(), "{name}: {stderr}");
            assert_eq!(stdout.trim(), value, "{name}");
            ran += 1;
            continue;
        }
        assert!(
            !run.status.success() && stdout.is_empty(),
            "{name}: {stdout}"
        );
        if expect.starts_with("reject") {
            assert!(stderr.contains(output.trim_end()), "{name}: {stderr}");
            rejected += 1;
        } else {
            assert!(!stderr.contains("E_SELECT_ARMS_"), "{name}: {stderr}");
            ran += 1;
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        ran >= 40 && rejected >= 60,
        "corpus is truncated: {ran} {rejected}"
    );
}
