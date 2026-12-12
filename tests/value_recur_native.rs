#[cfg(target_os = "linux")]
#[test]
fn immutable_state_recur_native_differential() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-value-recur-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let run = |mode: &str, source: &str| {
        let path = dir.join("main.atto");
        fs::write(&path, source).unwrap();
        Command::new("timeout")
            .args(["20s", env!("CARGO_BIN_EXE_orescranelift"), mode])
            .arg(path)
            .output()
            .unwrap()
    };
    let mut maps = Vec::new();
    for n in 1usize..=3 {
        for mut x in 0..(n + 1).pow(n as u32) {
            let mut refs = Vec::new();
            for _ in 0..n {
                refs.push(x % (n + 1));
                x /= n + 1;
            }
            maps.push(refs);
        }
    }
    maps.extend([
        vec![1, 0, 3, 2],
        vec![1, 2, 3, 0],
        vec![1, 0, 3, 2, 5, 4],
        vec![1, 1, 1, 6, 0, 4],
    ]);
    let mut count = 0;
    for refs in maps {
        let n = refs.len();
        let names = (0..n).map(|i| format!("a{i}")).collect::<Vec<_>>();
        let init = (0..n)
            .map(|i| format!("val {}:int={}", names[i], i + 1))
            .collect::<Vec<_>>()
            .join(",");
        let args = refs
            .iter()
            .map(|&i| {
                if i == n {
                    "7".to_owned()
                } else {
                    names[i].clone()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let packed = (0..n)
            .map(|i| format!("{}*{}", names[i], 10_i64.pow(i as u32)))
            .collect::<Vec<_>>()
            .join("+");
        for rounds in [1, 3] {
            let mut values = (1..=n as i64).collect::<Vec<_>>();
            for _ in 0..rounds {
                values = refs
                    .iter()
                    .map(|&i| if i == n { 7 } else { values[i] })
                    .collect();
            }
            let expected = values
                .iter()
                .enumerate()
                .map(|(i, v)| v * 10_i64.pow(i as u32))
                .sum::<i64>();
            let source = format!(
                "pub fnc main():int {{return loop (val i:int=0,{init}) {{if i >= {rounds} {{break {packed};}} recur(i+1,{args});}};}}"
            );
            let out = run("run", &source);
            assert_eq!(out.status.code(), Some(0), "{source}: {:?}", out);
            assert!(out.stderr.is_empty(), "{source}: {:?}", out);
            assert_eq!(out.stdout, format!("{expected}\n").as_bytes(), "{source}");
            count += 1;
        }
    }
    assert_eq!(count, 158);
    let base = "pub fnc main():int {return loop (val i:int=0,val a:int=1) {if i >= 1 {break a;} recur(i+1,a);};}";
    for bad in [
        base.replace("val a:int=1", "val i:int=1"),
        base.replace("recur(i+1,a)", "recur(i+1)"),
        base.replace("recur(i+1,a)", "recur(i+1,a,a)"),
        base.replace("recur(i+1,a)", "recur(i+1,z)"),
        base.replace("val a:int=1", "let a:int=1"),
        base.replace("val a:int=1", "val a:bool=1"),
        format!("{base} fnc trailing():int {{return 1;}}"),
    ] {
        let out = run("check", &bad);
        assert_eq!(out.status.code(), Some(1), "{bad}: {:?}", out);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
    let trap = "pub fnc main():int {return loop (val i:int=0,val a:int=9223372036854775807) {if i >= 1 {break i;} recur(i+1,a+1);};}";
    let out = run("run", trap);
    assert_eq!(out.status.code(), Some(1), "{:?}", out);
    assert!(out.stdout.is_empty());
    assert_eq!(out.stderr, b"orescranelift: i64 arithmetic overflow\n");
    let lazy = trap.replace("i >= 1", "i >= 0");
    let out = run("run", &lazy);
    assert_eq!(out.status.code(), Some(0), "{:?}", out);
    assert_eq!(out.stdout, b"0\n");
    println!("CRANELIFT_VALUE_RECUR_PASS guests={count} denials=7 eager_trap=1 lazy_break=1");
}
