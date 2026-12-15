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


// Same 38-inventory / 192-transition graph census as common #316,
// Rust #1667 and JS #876. This backend retains whole objects, not fragments.
#[test]
fn shared_variable_inventory_native_incremental() {
    use super::*;
    const NAMES: [&str; 3] = ["a", "b", "c"];
    const PAIRS: [(usize, usize); 6] = [(0,1),(0,2),(1,0),(1,2),(2,0),(2,1)];
    const ORDERS: [[usize; 3]; 6] = [[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
    fn has(m: u8, i: usize) -> bool { m & (1 << i) != 0 }
    fn source(p: u8, g: u8) -> String {
        let mut text = String::new();
        let mut main = String::from("0");
        for (i, name) in NAMES.iter().enumerate() {
            if !has(p,i) { continue; }
            let mut body = (i+1).to_string();
            for (k, &(a,b)) in PAIRS.iter().enumerate() {
                if a==i && has(g,k) { body.push_str(&format!("+{}()",NAMES[b])); }
            }
            text.push_str(&format!("fnc {name}():int{{return {body};}} "));
            main.push_str(&format!("+{name}()"));
        }
        text.push_str(&format!("pub fnc main():int{{return {main};}}"));
        text
    }
    fn value(g: u8, i: usize) -> i64 {
        (i+1) as i64 + PAIRS.iter().enumerate()
            .filter(|(k,(a,_))| *a==i && has(g,*k))
            .map(|(_,(_,b))| value(g,*b)).sum::<i64>()
    }
    fn oracle(p: u8,g: u8) -> i64 {
        (0..3).filter(|&i| has(p,i)).map(|i| value(g,i)).sum()
    }
    let mut graphs = Vec::new();
    for p in 0u8..8 { for g in 0u8..64 {
        if PAIRS.iter().enumerate().any(|(k,&(a,b))| has(g,k) && (!has(p,a)||!has(p,b))) { continue; }
        if ORDERS.iter().any(|rank| PAIRS.iter().enumerate().all(|(k,&(a,b))| !has(g,k)||rank[a]<rank[b])) {
            graphs.push((p,g));
        }
    }}
    assert_eq!(graphs.len(),38);
    let mut executions=0;
    for semantic in [false,true] {
        let mut transitions=0;
        for &(p,g) in &graphs { for &(q,h) in &graphs {
            if (p^q).count_ones()!=1 { continue; }
            let common=p&q;
            if PAIRS.iter().enumerate().any(|(k,&(a,b))| has(common,a)&&has(common,b)&&has(g^h,k)) { continue; }
            transitions+=1;
            let mut warm=if semantic { ObjectSession::semantic() } else { ObjectSession::default() };
            let a=source(p,g); let b=source(q,h);
            let baseline=warm.build(&a,false).unwrap();
            execute(&baseline.bytes,oracle(p,g)); executions+=1;
            let edited=warm.build(&b,false).unwrap();
            let cold=ObjectSession::default().build(&b,true).unwrap();
            assert_eq!(edited.bytes,cold.bytes);
            execute(&edited.bytes,oracle(q,h)); executions+=1;
            execute(&cold.bytes,oracle(q,h)); executions+=1;
            let bad=b.replace("return 0","return missing_inventory_provider()+0");
            assert!(warm.build(&bad,false).is_err());
            let retry=warm.build(&b,false).unwrap();
            assert!(retry.reused);
            assert_eq!(retry.bytes,edited.bytes);
            let restored=warm.build(&a,false).unwrap();
            assert_eq!(restored.bytes,baseline.bytes);
        }}
        assert_eq!(transitions,192);
    }
    assert_eq!(executions,1152);
    println!("CRANELIFT_INVENTORY_PASS transitions=384 executions={executions} rollback=384");
}
