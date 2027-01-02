//! Real native Cranelift JIT candidate probes for bounded scalar locals.
//! The presence of tests is not evidence of execution; source CI must run.
use std::io::Write;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SOURCE: AtomicU64 = AtomicU64::new(0);

fn guest(source: &str, extension: &str, args: &[&str]) -> Output {
    let sequence = NEXT_SOURCE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "orescranelift-local-{}-{sequence}.{extension}",
        std::process::id()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).expect("private fixture create_new");
    file.write_all(source.as_bytes()).expect("write fixture");
    drop(file);
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&path)
        .args(args)
        .output()
        .expect("execute real native Cranelift guest");
    std::fs::remove_file(path).expect("remove private guest source");
    output
}

fn accepts(source: &str, args: &[&str], expected: &str) {
    for extension in ["atto", "ores"] {
        let out = guest(source, extension, args);
        assert!(
            out.status.success(),
            "{extension} must execute: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
        assert!(
            out.stderr.is_empty(),
            "successful guest emitted diagnostics"
        );
    }
}

fn refuses(source: &str, args: &[&str], category: &str) {
    for extension in ["atto", "ores"] {
        let out = guest(source, extension, args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{extension}: compiler rejection must exit(1)"
        );
        assert!(
            out.stdout.is_empty(),
            "rejected source produced guest stdout"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.starts_with("orescranelift: "), "{stderr}");
        assert!(stderr.contains(category), "expected {category}: {stderr}");
        assert!(
            !stderr.contains("panicked at"),
            "compiler panic is not rejection"
        );
    }
}

#[test]
fn local_immutable_ssa_executes_in_native_jit() {
    for (source, args, expected) in [
        ("fnc main():int{int a=7;return a*6;}", &[][..], "42\n"),
        (
            "fnc main():int{int a=7;val b=a+35;return b;}",
            &[][..],
            "42\n",
        ),
        (
            "fnc main():int{const a=7;const b=a*6;return b;}",
            &[][..],
            "42\n",
        ),
        ("fnc main():int{const int a=7;return a*6;}", &[][..], "42\n"),
        ("fnc main():int{const a:int=7;return a*6;}", &[][..], "42\n"),
        (
            "fnc main():int{val a=7 as int;return a*6;}",
            &[][..],
            "42\n",
        ),
        (
            "fnc main(x:int):int{val a=x+1;val b=a*2;return b;}",
            &["20"][..],
            "42\n",
        ),
        (
            "fnc main(a:int,b:int):int{val c=Integer.rem(a,b);return c+41;}",
            &["9", "4"][..],
            "42\n",
        ),
        (
            "fnc main():int{int x=42;int y=1;return x;}",
            &[][..],
            "42\n",
        ),
        (
            "fnc main():int{const x=-9223372036854775808;return x;}",
            &[][..],
            "-9223372036854775808\n",
        ),
        (
            "fnc main():int{int x=7;return x as int * 6;}",
            &[][..],
            "42\n",
        ),
    ] {
        accepts(source, args, expected);
    }
}

#[test]
fn invalid_local_declarations_fail_before_jit() {
    for (source, category) in [
        ("fnc main():int{int a=a;return a;}", "unbound"),
        ("fnc main():int{int a=b;int b=7;return a;}", "unbound"),
        ("fnc main():int{int a=7;val a=8;return a;}", "duplicate"),
        ("fnc main(x:int):int{int x=7;return x;}", "duplicate"),
        (
            "fnc main():int{const a=9223372036854775807+1;return a;}",
            "E_CONST_OVERFLOW",
        ),
        (
            "fnc main():int{int a=1;set a <- 2;return a;}",
            "E_IMMUTABLE_REBIND",
        ),
        ("fnc main():int{let a=1;return a;}", "E_LET_UNSUPPORTED"),
    ] {
        refuses(source, &[], category);
    }
}

#[test]
fn unused_runtime_initializers_still_trap_eagerly() {
    refuses(
        "fnc main():int{int unused=9223372036854775807+1;return 42;}",
        &[],
        "E_CONST_OVERFLOW",
    );
    refuses(
        "fnc main(x:int):int{val unused=x+1;return 42;}",
        &["9223372036854775807"],
        "overflow",
    );
    refuses(
        "fnc main():int{val unused=Integer.rem(9,0);return 42;}",
        &[],
        "divisor zero",
    );
}

#[test]
fn scalar_locals_do_not_bypass_ownership_or_actor_admission() {
    for source in [
        "fnc main():int{int x=7;return borrow! x;}",
        "fnc main():int{int x=7;return spawn Worker();}",
        "fnc main():int{int x=7;return x%3;}",
        "fnc main():int{int x=7;return match x over 7 -> 42 end;}",
        "fnc main():int{int x=7;return x as bool;}",
    ] {
        refuses(source, &[], "");
    }
}

#[test]
fn ordinary_const_runtime_and_scalar_aliases_execute() {
    for statement in [
        "int a=x+2;",
        "const int a=x+2;",
        "const a:int=x+2;",
        "const a as int=x+2;",
        "const a=x+2;",
        "val int a=x+2;",
        "const mut int a=x+2;",
        "const mut a as int=x+2;",
    ] {
        accepts(
            &format!("fnc main(x:int):int{{{statement}return a;}}"),
            &["40"],
            "42\n",
        );
    }
    accepts(
        "fnc main(x:int):int{val a=x;const b=a;return b;}",
        &["42"],
        "42\n",
    );
    for statement in ["const a as int=x+1;", "int a=x+1;"] {
        refuses(
            &format!("fnc main(x:int):int{{{statement}return 42;}}"),
            &["9223372036854775807"],
            "overflow",
        );
    }
    refuses(
        "fnc main():int{const mut int a=1;set a <- 42;return a;}",
        &[],
        "E_IMMUTABLE_REBIND",
    );
    // Owner-approved local v2: val mut is the same fixed-root binding as
    // const mut, with exactly one redundancy warning rather than rejection.
    for extension in ["atto", "ores"] {
        let out = guest("fnc main():int{val mut int a=42;return a;}", extension, &[]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"42\n");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(stderr.starts_with("warning[redundant_mut] "), "{stderr}");
    }
    for extension in ["atto", "ores"] {
        let out = guest(
            "fnc main():int{val mut int a=1;set a <- 42;return a;}",
            extension,
            &[],
        );
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("E_IMMUTABLE_REBIND"), "{stderr}");
        assert!(!stderr.contains("panicked at"), "{stderr}");
    }
    refuses(
        "fnc main():int{const int a=1;const a as int=42;return a;}",
        &[],
        "duplicate",
    );
}

#[test]
fn typed_binding_arrow_native_guest() {
    for body in [
        "let int b=21;let int a<-b;return a+b;",
        "let int a=0;let int b=21;set a<-b;return a+b;",
        "let int a<-42;return a;",
        "let int a=0;set a<-42;return a;",
        "let int a<-21+21;return a;",
        "let int a=21;let int a<-a;return a+a;",
    ] {
        accepts(&format!("fnc main():int{{{body}}}"), &[], "42\n");
    }
    for body in [
        "const int a<-42;return a;",
        "int a<-42;return a;",
        "val int a<-42;return a;",
        "let int a=0;set! a<-42;return a;",
        "let int a=0;a<-42;return a;",
        "let int a=0;set missing<-42;return a;",
        "let int a=42;set a<-a;return a;",
        "let int a<-true;return a;",
        "let int a< -42;return a;",
        "let int a<-b;return a;",
    ] {
        refuses(&format!("fnc main():int{{{body}}}"), &[], "");
    }
}

#[test]
fn primitive_declarations_require_explicit_initializers() {
    for statement in [
        "int x;",
        "bool x;",
        "string x;",
        "let int x;",
        "val int x;",
        "const int x;",
        "let x: int;",
        "const x as int;",
        "const mut int x;",
        "val x;",
        "let x;",
    ] {
        refuses(
            &format!("fnc main():int{{{statement}return 42;}}"),
            &[],
            "E_MISSING_INITIALIZER",
        );
    }
    accepts("fnc main():int{const x:=42;return x.value;}", &[], "42\n");
    accepts("fnc main():int{int x=42;return x;}", &[], "42\n");
}

#[test]
fn explicit_scalar_parameter_rebind_preserves_prior_versions() {
    for source in [
        "fnc main(rebind int n):int{set n <- n+1;set n <- n+1;return n;}",
        "fnc main(rebind n:int):int{set n <- n+2;return n;}",
        "fnc main(rebind int n):int{val old=n;set n <- n+2;return n-old+40;}",
        "fnc main(rebind int n):int{set n <- n+1;return sync task<int>{val x=n+1;return x;};}",
    ] {
        accepts(source, &["40"], "42\n");
        refuses(source, &["9223372036854775807"], "overflow");
        accepts(source, &["40"], "42\n");
    }
    accepts("fnc main(rebind:int):int{return rebind;}", &["42"], "42\n");
    for (source, diagnostic) in [
        (
            "fnc main(int n):int{set n <- 42;return n;}",
            "E_IMMUTABLE_REBIND",
        ),
        (
            "fnc main(rebind int n):int{n=42;return n;}",
            "E_ASSIGN_NEEDS_ARROW",
        ),
        (
            "fnc main(rebind int n):int{set missing <- 42;return n;}",
            "E_IMMUTABLE_REBIND",
        ),
        ("fnc main(rebind rebind int n):int{return n;}", "E_SYNTAX"),
        (
            "fnc main(rebind int n):int{set n <- 42;set n <- missing;return n;}",
            "unbound",
        ),
        (
            "fnc main(rebind int n):int{set n <- 41;return sync task<int>{val x=n;set n <- 42;return x;};}",
            "E_TASK_LOCAL",
        ),
    ] {
        refuses(source, &["40"], diagnostic);
    }
}

#[test]
fn set_parameter_and_checked_compound_versions() {
    for source in [
        "fnc main(set int n):int{set n <- n+2;return n;}",
        "fnc main(set n:int):int{set n <- n+2;return n;}",
        "fnc main(set int n):int{set n++;set ++n;return n;}",
        "fnc main(rebind int n):int{set n+=4;set n--;set --n;return n;}",
        "fnc main(set int n):int{val old=n;set n <- 2;return old+n;}",
        "fnc main(set int n):int{set n <- n+1;return sync task<int>{val x=n+1;return x;};}",
    ] {
        accepts(source, &["40"], "42\n");
    }
    refuses(
        "fnc main(set int n):int{set n++;return n;}",
        &["9223372036854775807"],
        "overflow",
    );
    refuses(
        "fnc main(set int n):int{set n--;return n;}",
        &["-9223372036854775808"],
        "overflow",
    );
    for (source, diagnostic) in [
        (
            "fnc main(int n):int{set n++;return n;}",
            "E_IMMUTABLE_REBIND",
        ),
        (
            "fnc main(set int n):int{n=42;return n;}",
            "E_ASSIGN_NEEDS_ARROW",
        ),
        (
            "fnc main(set int n):int{set missing <- 42;return n;}",
            "E_IMMUTABLE_REBIND",
        ),
        ("fnc main(set int n):int{set n+ =2;return n;}", "E_SYNTAX"),
        ("fnc main(set set int n):int{return n;}", "E_SYNTAX"),
        ("fnc main(set rebind int n):int{return n;}", "E_SYNTAX"),
        ("fnc main(set int n):int{set ++n++;return n;}", ""),
    ] {
        refuses(source, &["40"], diagnostic);
    }
}

#[test]
fn synthetic_linked_bindings_do_not_change_primary_scalar_dispatch() {
    accepts("fnc main(x:int):int{int a=x+2;return a;}", &["40"], "42\n");
    refuses("fnc main():int{int a=a;return a;}", &[], "unbound");
    refuses(
        "fnc main():int{int unused=9223372036854775807+1;return 42;}",
        &[],
        "E_CONST_OVERFLOW",
    );
    // A real tuple pipeline still needs the linked native route.
    let out = guest(
        "fnc main():int{return (20,22) |> |(a,b)| -> a+b;}",
        "atto",
        &[],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"42\n");
    assert!(out.stderr.is_empty());
}
