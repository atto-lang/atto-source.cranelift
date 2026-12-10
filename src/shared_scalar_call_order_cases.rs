// Generated from the exact shared 48-case JSON corpus. Checked by CI.
const CASES: &[(&str, &str, i64)] = &[
        ("order-00-original", "fnc a():int{return 10;} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-00-swapped", "fnc a():int{return 10;} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-01-original", "fnc a():int{return 10;} fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-01-swapped", "fnc a():int{return 10;} fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-02-original", "fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-02-swapped", "fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-03-original", "fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;}", 120),
        ("order-03-swapped", "fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;}", 210),
        ("order-04-original", "fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-04-swapped", "fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-05-original", "fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;}", 120),
        ("order-05-swapped", "fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;}", 210),
        ("order-06-original", "fnc b():int{return 20;} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-06-swapped", "fnc b():int{return 20;} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-07-original", "fnc b():int{return 20;} fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-07-swapped", "fnc b():int{return 20;} fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-08-original", "fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-08-swapped", "fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-09-original", "fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;}", 120),
        ("order-09-swapped", "fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;}", 210),
        ("order-10-original", "fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-10-swapped", "fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-11-original", "fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;}", 120),
        ("order-11-swapped", "fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;}", 210),
        ("order-12-original", "fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-12-swapped", "fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-13-original", "fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;}", 120),
        ("order-13-swapped", "fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;}", 210),
        ("order-14-original", "fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} fnc a():int{return 10;} pub fnc main():int{return pair(a(),b());}", 120),
        ("order-14-swapped", "fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} fnc a():int{return 10;} pub fnc main():int{return pair(b(),a());}", 210),
        ("order-15-original", "fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;}", 120),
        ("order-15-swapped", "fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;}", 210),
        ("order-16-original", "fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;} fnc b():int{return 20;}", 120),
        ("order-16-swapped", "fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;} fnc b():int{return 20;}", 210),
        ("order-17-original", "fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;} fnc a():int{return 10;}", 120),
        ("order-17-swapped", "fnc pair(int x,int y):int{return x*10+y;} pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;} fnc a():int{return 10;}", 210),
        ("order-18-original", "pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-18-swapped", "pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-19-original", "pub fnc main():int{return pair(a(),b());} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;}", 120),
        ("order-19-swapped", "pub fnc main():int{return pair(b(),a());} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;}", 210),
        ("order-20-original", "pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;}", 120),
        ("order-20-swapped", "pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;} fnc a():int{return 10;} fnc pair(int x,int y):int{return x*10+y;}", 210),
        ("order-21-original", "pub fnc main():int{return pair(a(),b());} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;}", 120),
        ("order-21-swapped", "pub fnc main():int{return pair(b(),a());} fnc b():int{return 20;} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;}", 210),
        ("order-22-original", "pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} fnc b():int{return 20;}", 120),
        ("order-22-swapped", "pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;} fnc a():int{return 10;} fnc b():int{return 20;}", 210),
        ("order-23-original", "pub fnc main():int{return pair(a(),b());} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} fnc a():int{return 10;}", 120),
        ("order-23-swapped", "pub fnc main():int{return pair(b(),a());} fnc pair(int x,int y):int{return x*10+y;} fnc b():int{return 20;} fnc a():int{return 10;}", 210),
];
#[test]
fn shared_scalar_call_order_native_incremental() {
    use super::*;
    let mut session = ObjectSession::default();
    let mut clean = ObjectSession::default();
    assert_eq!(CASES.len(), 48);
    let mut executed=0;
    for &(id,source,expected) in CASES {
        let cold=clean.build(source,true).unwrap_or_else(|e| panic!("{id}: {e}"));
        let edit=session.build(source,false).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(edit.bytes,cold.bytes,"{id}: clean/edit bytes");
        let warm=session.build(source,false).unwrap();
        assert!(warm.reused,"{id}: exact warm reuse");
        assert_eq!(warm.bytes,cold.bytes,"{id}: warm bytes");
        for b in [&cold.bytes,&edit.bytes,&warm.bytes] { execute(b,expected); executed+=1; }
        assert!(session.build("pub fnc main(): int { return missing; }",false).is_err());
        assert_eq!(session.build(source,false).unwrap().bytes,cold.bytes);
    }
    for bad in [
        "pub fnc main():int{return a();} fnc a():int{return a();}",
        "fnc a():int{return b();} pub fnc main():int{return a();} fnc b():int{return a();}",
        "pub fnc main():int{return missing();} fnc a():int{return 1;}",
        "pub fnc main():int{return a();} fnc a(int x):int{return x;}",
        "fnc a():int{return 1;} fnc a():int{return 2;} pub fnc main():int{return a();}",
        "fnc a():int{return main();} pub fnc main():int{return a();}",
    ] { assert!(session.build(bad,false).is_err(),"{bad}"); }
    assert_eq!(session.build(CASES[47].1,false).unwrap().bytes,clean.build(CASES[47].1,true).unwrap().bytes);
    assert_eq!(executed,144);
    println!("CRANELIFT_SHARED_SCALAR_PASS cases=48 invocations={executed} rollback=48");
}
