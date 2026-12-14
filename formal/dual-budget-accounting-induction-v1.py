import pathlib, subprocess, sys
p=pathlib.Path(__file__).with_name("dual-budget-accounting-induction-v1.smt2")
src=p.read_text()
expected=["unsat"]*8+["sat"]*4
def run(s):
    r=subprocess.run(["z3","-in","-smt2"],input=s,text=True,capture_output=True,timeout=30,check=True)
    assert not r.stderr, r.stderr
    a=r.stdout.splitlines()
    assert len(a)==12 and all(x in ("sat","unsat") for x in a),a
    return a
assert run(src)==expected
for old,new,index in [
    (" (<= p (- pcap reserved))))"," true))",0),
    ("and reclaim authentic (> x 0)","and reclaim (> x 0)",5),
    ("(ite admit p (ite refund 0 xp))","(ite admit c (ite refund 0 xp))",2),
    ("(ite admit p (ite refund 0 xp))","(ite admit p xp)",3),
]:
    assert src.count(old)==1,old
    result=run(src.replace(old,new))
    assert result[index]=="sat",(index,result)
    print("MUTANT_DETECTED",index)
print("DUAL_BUDGET_MODEL_PASS 8 UNSAT 4 SAT 4 MUTANTS ABSTRACT_ONLY")
