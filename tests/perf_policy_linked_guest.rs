//! Executes real linked scalar Cranelift guests, not full AOT or actor instrumentation.
use std::{collections::BTreeSet, fs, process::Command};

const POLICY: &str = include_str!("../core/perf_policy.atto");
const VECTORS: &str = include_str!("fixtures/perf-policy-v1/vectors.tsv");

fn function(op: &str) -> (&'static str, usize, bool) {
    match op {
        "sample" => ("perf_should_sample", 2, true),
        "probe" => ("perf_valid_probe", 1, true),
        "duration" => ("perf_duration_ns", 2, false),
        "admit" => ("perf_can_record", 3, true),
        "drop" => ("perf_next_dropped", 1, false),
        _ => panic!("unknown vector group: {op}"),
    }
}
fn body(name: &str) -> &str {
    // Preserve the backend's exact original function, removing only module wrapper.
    let start = POLICY.find(&format!("pub fnc {name}(")).expect("missing policy");
    let tail = &POLICY[start..];
    let stop = tail.find("\n  }").expect("missing function end") + 4;
    &tail[..stop]
}
fn scalar(s: &str) -> String {
    match s {
        "true" | "false" => s.to_owned(),
        "-9223372036854775808" => "(-9223372036854775807 - 1)".to_owned(),
        _ => s.parse::<i64>().expect("canonical i64").to_string(),
    }
}

#[test]
fn canonical_policy_vectors_execute_as_linked_guests() {
    let dir = std::env::temp_dir().join(format!("atto-perf-policy-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let _cleanup = Cleanup(dir.clone());
    let mut seen = BTreeSet::new();
    let mut failures = Vec::new();
    for (i, row) in VECTORS.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).enumerate() {
        let fields: Vec<_> = row.split('|').collect();
        assert_eq!(fields.len(), 3, "{row}");
        assert!(seen.insert((fields[0], fields[1])), "duplicate vector: {row}");
        let (name, arity, boolean) = function(fields[0]);
        let args: Vec<_> = fields[1].split(',').map(scalar).collect();
        assert_eq!(args.len(), arity, "{row}");
        let expected = scalar(fields[2]);
        let call = format!("{name}({})", args.join(", "));
        let condition = if boolean {
            assert!(matches!(expected.as_str(), "true" | "false"));
            if expected == "true" { call } else { format!("!({call})") }
        } else {
            format!("({call}) eq {expected}")
        };
        let guest = format!("{}\npub fnc main(): int {{ if {condition} then return 42; fi return 1; }}\n", body(name));
        let path = dir.join(format!("case-{}.atto", i + 1));
        fs::write(&path, guest).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("run").arg(&path).output().expect("real compiler execution");
        if !result.status.success() || String::from_utf8_lossy(&result.stdout).trim() != "42" || !result.stderr.is_empty() {
            failures.push(format!("row {}: {row}: status={:?}, stdout={:?}, stderr={:?}",
                i + 1, result.status.code(), String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)));
        }
    }
    assert_eq!(seen.len(), 53);
    assert!(failures.is_empty(), "{} of 53 cases failed:\n{}", failures.len(), failures.join("\n"));
}
