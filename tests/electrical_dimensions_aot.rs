use std::{fs, process::Command};
#[cfg(unix)]
#[test]
fn electrical_corpus_links_and_executes_native_objects() {
    let dir = std::env::temp_dir().join(format!("atto-electrical-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let harness = dir.join("host.c");
    let bin = dir.join("guest");
    fs::write(
        &harness,
        r#"
#include <stdint.h>
#include <stdlib.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(int argc,char**argv){
  assert(argc==3); int64_t out=1234567;
  int32_t status=oreslang_scalar_entry(0,0,0,0,&out);
  assert(status==atoi(argv[1]));
  assert(out==(status==0?strtoll(argv[2],0,10):1234567));
}
"#,
    )
    .unwrap();
    let mut counts = [0; 3];
    let mut ids = std::collections::BTreeSet::new();
    for line in include_str!("fixtures/electrical-dimensions-v1.tsv")
        .lines()
        .filter(|x| !x.starts_with('#'))
    {
        let row: Vec<_> = line.split('\t').collect();
        assert_eq!(row.len(), 4);
        let (id, kind, want, src) = (row[0], row[1], row[2], row[3]);
        assert!(ids.insert(id));
        fs::write(&source, src).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&source)
            .output()
            .unwrap();
        if kind == "diagnostic" {
            counts[1] += 1;
            assert!(!out.status.success() && out.stdout.is_empty(), "{id}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(want),
                "{id}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            continue;
        }
        assert!(
            out.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let (status, value) = match kind {
            "value" => {
                counts[0] += 1;
                ("0", want)
            }
            "arithmeticFailure" => {
                counts[2] += 1;
                (
                    match want {
                        "divisionByZero" => "2",
                        "integerOverflow" => "1",
                        _ => panic!("{id}"),
                    },
                    "0",
                )
            }
            _ => panic!("{id}"),
        };
        fs::write(&obj, out.stdout).unwrap();
        let link = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Werror"])
            .arg(&harness)
            .arg(&obj)
            .arg("-o")
            .arg(&bin)
            .output()
            .unwrap();
        assert!(
            link.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&link.stderr)
        );
        assert!(
            Command::new(&bin)
                .args([status, value])
                .status()
                .unwrap()
                .success(),
            "{id}"
        );
        println!("ELECTRICAL_NATIVE_PASS {id}");
    }
    assert_eq!(ids.len(), 27);
    assert_eq!(counts, [17, 8, 2]);
}
