//! Same CLI contract for Forge and Cranelift. Run via CTest or cargo test.
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

fn invoke(mode: &str, source: &str, workers: usize) -> Output {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = fs::canonicalize(std::env::temp_dir()).unwrap();
    let file: PathBuf = root.join(format!(
        "counter-{}-{}.atto",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&file).unwrap();
    f.write_all(source.as_bytes()).unwrap();
    drop(f);
    let exe = option_env!("CARGO_BIN_EXE_orescranelift")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("COUNTER_COMPILER").unwrap().into());
    let out = Command::new(exe)
        .env("ATTO_COUNTER_WORKERS", workers.to_string())
        .arg(mode)
        .arg(&file)
        .output()
        .unwrap();
    fs::remove_file(file).unwrap();
    out
}
fn ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "{} {:?}",
        String::from_utf8_lossy(&out.stderr),
        out.status
    );
    String::from_utf8(out.stdout).unwrap()
}
fn denied(out: Output, needle: &str) {
    assert!(
        out.status.code().is_some_and(|c| c > 0)
            && out.stdout.is_empty()
            && String::from_utf8_lossy(&out.stderr).contains(needle),
        "{out:?}"
    );
}
fn program(body: &str) -> String {
    format!(
        "import module sharded_counter as c from \"atto.std/sharded_counter\";
        pub async fnc main(): void {{ val h = c.automatic_int(); {body} return; }}"
    )
}
macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/sharded-counter/", $name, ".atto"))
    };
}

#[test]
fn shared_guests() {
    for (source, want) in [
        (fixture!("core_counter_math"), "0\n"),
        (fixture!("tasks"), "0|8042|3.75"),
        (
            fixture!("u64"),
            "18446744073709551615|0|9223372036854775808|0|12000|8",
        ),
        (fixture!("unsigned"), "4294967295|4294967295|0|2147483648|0"),
        (fixture!("resize"), "24000|8|1.5"),
    ] {
        assert_eq!(ok(invoke("check", source, 2)), "");
        let ir = ok(invoke("ir", source, 2));
        assert!(ir.contains("counter_math.wrapping_add"));
        if source.contains("sharded_counter") {
            assert!(ir.contains("sharded_counter.value_int"));
        }
        if source == fixture!("tasks") {
            assert!(ir.contains("task.left"));
            if option_env!("CARGO_BIN_EXE_orescranelift").is_some() {
                assert!(ir.contains("function ") && ir.contains("brif") && ir.contains("call "));
            }
        }
        for width in [1, 2, 8] {
            assert_eq!(ok(invoke("run", source, width)), want)
        }
    }
}

#[test]
fn aliases_routing_growth_and_retention() {
    let source = program(
        r#"
        val Future<void> a = cpu task { c.add_int(h,7); return; };
        val Future<void> b = cpu task { c.add_int(h,11); return; };
        await b; await a;
        stdio.stdout.write(h.retained_shards()); stdio.stdout.write("|");
        stdio.stdout.write(h.load_shard(1)); stdio.stdout.write("|");
        c.resize_int(h,4096);
        c.resize_int(h,1);
        c.add_int(h,9223372036854775807);
        stdio.stdout.write(h.retained_shards()); stdio.stdout.write("|");
        stdio.stdout.write(c.value_int(h));
    "#,
    );
    for (workers, want) in [(1, "2|18"), (2, "3|7"), (32, "33|7")] {
        assert_eq!(
            ok(invoke("run", &source, workers)),
            format!("{want}|4096|-9223372036854775791")
        );
    }
    for workers in [0, 33] {
        denied(
            invoke("run", &source, workers),
            "invalid ATTO_COUNTER_WORKERS",
        )
    }
}

#[test]
fn reject_before_publication() {
    for mode in ["check", "ir", "run"] {
        denied(invoke(mode, fixture!("neg_u64_delta"), 2), "argument type");
        denied(
            invoke(mode, fixture!("neg_u64_overflow"), 2),
            "invalid u64 literal",
        );
        for body in [
            "h.add(1u64);",
            "val x=c.new_u64(1); x.add(-1u64);",
            "val x=c.new_u64(1); x.add(1.0);",
            "val x=c.new_u64(1); c.value_int(x);",
            "val x: ShardedCounter<int> = c.automatic_u64();",
            "val x: u64 = c.value_int(h);",
            "c.value_u64(h);",
            "val x=c.new_u64(0);",
        ] {
            denied(invoke(mode, &program(body), 2), "");
        }
        denied(
            invoke(mode, fixture!("neg_counter_delta"), 2),
            "argument type mismatch",
        );
        denied(
            invoke(mode, fixture!("neg_counter_width"), 2),
            "invalid counter parallelism",
        );
        for (body, reason) in [
            ("val x=7/2;", "E_INT_DIVISION"),
            (
                "val Future<void> a = cpu task { c.add_int(h,1); return; };",
                "must be awaited",
            ),
            (
                "val Future<void> a = cpu task { c.add_int(h,1); return; }; await a; await a;",
                "exactly once",
            ),
            (
                "val x=1; val Future<void> a = cpu task { c.add_int(h,x); return; }; await a;",
                "one immutable counter",
            ),
            (
                "val x=c.new_int(1); val Future<void> a = cpu task { c.add_int(h,1); c.add_int(x,1); return; }; await a;",
                "one immutable counter",
            ),
            ("val x=c.new_int(-1);", "invalid counter parallelism"),
            ("c.add_int(c.automatic_int(),3);", "immutable local"),
            ("let x=c.new_int(1);", "top-level val"),
            ("val x=new ShardedCounter<int>();", "expected identifier"),
            ("val bool x=1;", "invalid binding type"),
            ("val int x: int=1;", "expected"),
            ("h.set_parallelism(0);", "invalid counter method"),
            (
                "val x=c.new_float(2); c.add_int(x,1);",
                "argument type mismatch",
            ),
            ("c.unknown(h);", "unknown module function"),
        ] {
            denied(invoke(mode, &program(body), 2), reason)
        }
        for bad in [
            program("").replace("atto.std/sharded_counter", "./sharded_counter.atto"),
            program("").replace("atto.std/sharded_counter", "atto.std/fs"),
            program("").replace(
                "pub async",
                "import module fs from \"atto.std/fs\"; pub async",
            ),
            program("").replace(
                "pub async",
                "import module sharded_counter from \"atto.std/sharded_counter\"; pub async",
            ),
            program("").replace("as c", "as stdio"),
            program("") + " pub fnc extra(): void { return; }",
        ] {
            denied(invoke(mode, &bad, 2), "")
        }
    }
}
#[test]
fn failed_tasks_and_dynamic_errors() {
    for (body, reason) in [
        (
            "val w=4097; val x=c.new_int(w);",
            "invalid counter parallelism",
        ),
        (
            "stdio.stdout.write(h.load_shard(-1));",
            "shard index out of bounds",
        ),
        (
            "stdio.stdout.write(h.load_shard(4294967296));",
            "shard index out of bounds",
        ),
        (
            "val Future<void> a=cpu task { val x=h.load_shard(99); return; }; await a;",
            "shard index out of bounds",
        ),
        (
            "val Future<void> a=cpu task { c.add_int(h,1); return; }; val x=Integer.div_trunc(1,0); await a;",
            "arithmetic failed",
        ),
        ("val x=9223372036854775807+1;", "arithmetic failed"),
    ] {
        denied(
            invoke(
                "run",
                &program(&format!("stdio.stdout.write(\"hidden\"); {body}")),
                2,
            ),
            reason,
        );
    }
}
#[test]
fn short_circuit_skips_effects() {
    let source = program(
        "if true || c.add_u64(h,0,42) then c.add_int(h,1); fi
        if false && c.add_u64(h,0,43) then c.add_int(h,2); fi
        stdio.stdout.write(c.value_int(h));",
    );
    assert_eq!(ok(invoke("run", &source, 2)), "1");
}

#[test]
fn concurrent_fractional_writers_and_slot_reuse() {
    let mut body = String::from("val x = c.automatic_float();");
    for n in 0..32 {
        body.push_str(&format!(
            "val Future<void> f{n} = cpu task {{
                for (let i=0; i<250; set i <- i+1) {{ c.add_float(x,0.25); }}
                return;
            }};"
        ));
    }
    body.push_str("c.resize_float(x,64); c.resize_float(x,1);");
    for n in (0..32).rev() {
        body.push_str(&format!("await f{n};"));
    }
    body.push_str("stdio.stdout.write(c.value_float(x));");
    for width in [1, 4, 32] {
        assert_eq!(ok(invoke("run", &program(&body), width)), "2000.0");
    }
    body.push_str("val Future<void> extra=cpu task { c.add_float(x,1.0); return; }; await extra;");
    denied(invoke("ir", &program(&body), 2), "available task slot");
}
