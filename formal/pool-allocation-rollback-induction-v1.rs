use std::{io::Write,process::{Command,Stdio}};
const SOURCE:&str=include_str!("pool-allocation-rollback-induction-v1.smt2");
fn solve(input:&str)->Vec<String>{
    let mut child=Command::new("timeout").args(["30","z3","-in","-smt2"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("start solver");
    child.stdin.take().unwrap().write_all(input.as_bytes()).expect("write model");
    let out=child.wait_with_output().expect("solver result");
    assert!(out.status.success(),"{:?}",out.status);
    assert!(out.stderr.is_empty(),"{}",String::from_utf8_lossy(&out.stderr));
    let text=String::from_utf8(out.stdout).expect("UTF-8");
    assert!(text.ends_with('\n'));
    let rows:Vec<_>=text.lines().map(str::to_owned).collect();
    assert_eq!(rows.len(),11);
    assert!(rows.iter().all(|x|x=="sat"||x=="unsat"));
    rows
}
fn main(){
    assert_eq!(solve(SOURCE),["unsat","unsat","unsat","unsat","unsat","unsat","unsat","sat","sat","sat","sat"]);
    for (old,new,index) in [
        ("(and (= action 2) (= held requested))","(= action 2)",5),
        ("(ite abort held 0)","0",3),
        ("(or abort publish)","publish",3),
        ("(ite publish (+ pool_count 1) pool_count)","(+ pool_count 1)",6),
    ]{
        assert_eq!(SOURCE.matches(old).count(),1,"{old}");
        assert_eq!(solve(&SOURCE.replacen(old,new,1))[index],"sat");
        println!("ROLLBACK_MUTANT_DETECTED {index}");
    }
    println!("POOL_ROLLBACK_MODEL_PASS 7 UNSAT 4 SAT 4 MUTANTS ABSTRACT_ONLY");
}
