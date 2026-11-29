use orescranelift::{backend, frontend, incremental_object::ObjectSession};
const A: &str = "pub fnc main(): int { return 41+1; }";
const B: &str = "pub fnc main(): int { return 41+2; }";

#[test]
fn exact_object_session_preserves_current_compiler_results() {
    let mut s = ObjectSession::default();
    let a = s.build(A, false).unwrap();
    assert!(!a.reused && a.retained);
    assert_eq!(a.bytes, backend::emit_object(&frontend::parse(A).unwrap()).unwrap());
    assert_eq!(s.retained_bytes(), A.len() + a.bytes.len());
    assert_eq!(s.build(A, false).unwrap().bytes, a.bytes);
    assert!(s.build(A, false).unwrap().reused);
    let invalid = "pub fnc main(): int { return missing; }";
    assert_eq!(s.build(invalid, false).unwrap_err(), frontend::parse(invalid).unwrap_err());
    assert!(s.build(A, false).unwrap().reused);
    let b = s.build(B, false).unwrap();
    assert!(!b.reused && b.retained);
    assert_ne!(b.bytes, a.bytes);
    assert_eq!(s.build(B, true).unwrap().bytes, b.bytes);
    assert!(s.build(B, false).unwrap().reused);
}

#[test]
fn retention_budget_is_not_compiler_admission() {
    let expected = backend::emit_object(&frontend::parse(A).unwrap()).unwrap();
    let cost = A.len()+expected.len();
    for budget in [0, cost-1, cost] {
        let mut s = ObjectSession::with_byte_budget(budget).unwrap();
        let a = s.build(A, false).unwrap();
        assert_eq!(a.bytes,expected);
        assert_eq!(a.retained,budget==cost);
        assert_eq!(s.build(A, false).unwrap().reused,budget==cost);
        assert!(s.retained_bytes()<=budget);
    }
    assert!(ObjectSession::with_byte_budget(4*1024*1024+1).is_err());
}

#[test]
fn reusable_library_objects_execute_as_native_guests() {
    let dir=std::env::temp_dir().join(format!("atto-clif-library-session-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let _cleanup=Cleanup(dir.clone());
    let host=dir.join("host.c");
    std::fs::write(&host,"#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-1;int32_t rc=oreslang_scalar_entry(0,0,0,0,&out);return rc==0?(int)out:255;}\n").unwrap();
    let mut s=ObjectSession::default();
    for (i,(source,expected)) in [(A,42),(B,43)].into_iter().enumerate(){
        let cold=s.build(source,true).unwrap();
        let warm=s.build(source,false).unwrap();
        assert!(warm.reused);
        assert_eq!(cold.bytes,warm.bytes);
        let obj=dir.join(format!("guest-{i}.o"));let exe=dir.join(format!("guest-{i}"));
        std::fs::write(&obj,warm.bytes).unwrap();
        assert!(std::process::Command::new("cc").arg(&host).arg(&obj).arg("-o").arg(&exe).status().unwrap().success());
        assert_eq!(std::process::Command::new(&exe).status().unwrap().code(),Some(expected));
        println!("CLIF_LIBRARY_NATIVE|result={expected}");
    }
}
