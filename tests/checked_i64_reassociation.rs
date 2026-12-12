use std::{fs, path::PathBuf, process::Command};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn checked_reassociation_native_jit() {
    let dir = Scratch(std::env::temp_dir().join(format!(
        "atto-cranelift-reassociation-{}",
        std::process::id()
    )));
    fs::create_dir(&dir.0).unwrap();
    let left = dir.0.join("left.atto");
    let right = dir.0.join("right.atto");
    fs::write(&left, "fnc main(a:int,b:int,c:int):int{return (a+b)+c;}").unwrap();
    fs::write(&right, "fnc main(a:int,b:int,c:int):int{return a+(b+c);}").unwrap();
    let edge = [i64::MIN, -1, 0, 1, i64::MAX];
    let mut counts = [0; 2];
    let mut distinct = 0;
    for a in edge {
        for b in edge {
            for c in edge {
                let l = a.checked_add(b).and_then(|v| v.checked_add(c));
                let r = b.checked_add(c).and_then(|v| a.checked_add(v));
                if l != r {
                    distinct += 1;
                }
                for (path, expected) in [(&left, l), (&right, r)] {
                    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
                        .arg("run")
                        .arg(path)
                        .args([a.to_string(), b.to_string(), c.to_string()])
                        .output()
                        .unwrap();
                    match expected {
                        Some(v) => {
                            assert!(out.status.success(), "{a} {b} {c}: {:?}", out);
                            assert_eq!(out.stdout, format!("{v}\n").as_bytes());
                            assert!(out.stderr.is_empty());
                            counts[0] += 1;
                        }
                        None => {
                            assert_eq!(out.status.code(), Some(1), "{a} {b} {c}: {:?}", out);
                            assert!(out.stdout.is_empty());
                            let err = String::from_utf8_lossy(&out.stderr);
                            assert!(
                                err.starts_with("orescranelift: ")
                                    && err.contains("overflow")
                                    && !err.contains("panicked at"),
                                "{err}"
                            );
                            counts[1] += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(counts.iter().sum::<i32>(), 250);
    assert!(counts[0] > 0 && counts[1] > 0 && distinct > 0);
    println!(
        "CRANELIFT_REASSOCIATION_PASS cases=250 returns={} traps={} distinct={}",
        counts[0], counts[1], distinct
    );
}
