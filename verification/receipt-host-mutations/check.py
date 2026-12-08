#!/usr/bin/env python3
"""Disposable accounting mutations of actual host source; no runtime edits in checkout.
Every mutant must compile, terminate cleanly, and disagree with a pinned witness.
"""
import importlib.util
import itertools
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT=Path(__file__).resolve().parents[2]
D=Path("verification/receipt-host-product")
PROFILES={
 "forge":("runtime/MultiPoolReservationLedgerV1.hpp","adapter.cpp","{8,8}","{4,4}"),
 "llvm":("src/main/cpp/oreslang/runtime/MultiPoolReservationLedgerV1.hpp","adapter.cpp","{8,8}","{4,4}"),
 "rs":("src/multi_pool_reservation_ledger_v1.rs","adapter.rs","[8,8]","[4,4]"),
 "cranelift":("src/multi_pool_reservation_ledger_v1.rs","adapter.rs","[8,8]","[4,4]"),
 "js":("src/multi-pool-reservation-ledger-v1.mjs","adapter.mjs","[8n,8n]","[4n,4n]"),
 "wasm":("src/multi-pool-reservation-ledger-v1.mjs","adapter.mjs","[8n,8n]","[4n,4n]"),
 "java":("src/main/java/dev/atto/runtime/memory/MultiPoolReservationLedgerV1.java","ReceiptProductAdapter.java","{8,8}","{4,4}"),
 "net":("runtime/Ores.Net.Runtime/MultiPoolReservationLedgerV1.cs","Program.cs","[8UL,8UL]","[4UL,4UL]"),
}
# Three arithmetic/accounting regressions, not changes to receipt authority.
MUTATIONS={
 "adapter.cpp":[("used_[i] += e.charges[i];","used_[i] += e.charges[i] - e.charges[i];"),
                ("used_[i] -= e.charges[i];","used_[i] -= e.charges[i] - e.charges[i];"),
                ("cap_[i] - used_[i]","cap_[i]")],
 "adapter.rs":[("state.used[p] += amount;","state.used[p] += amount - amount;"),
               ("state.used[p] -= charge;","state.used[p] -= charge - charge;"),
               ("self.caps[p] - state.used[p]","self.caps[p]")],
 "adapter.mjs":[("used[p]+=debit[p]","used[p]+=debit[p]-debit[p]"),
                ("used[p]-=charges[i]","used[p]-=charges[i]-charges[i]"),
                ("caps[p]-used[p]","caps[p]")],
 "ReceiptProductAdapter.java":[("used[p] += scratch[p];","used[p] += scratch[p] - scratch[p];"),
                 ("used[p] -= charges[s][p];","used[p] -= charges[s][p] - charges[s][p];"),
                 ("caps[p] - used[p]","caps[p]")],
 "Program.cs":[("used[p]+=scratch[p]","used[p]+=scratch[p]-scratch[p]"),
               ("used[p]-=charges[i]","used[p]-=charges[i]-charges[i]"),
               ("caps[p]-used[p]","caps[p]")],
}
WITNESSES=[
 ("missing_debit","0 0 0\n",["1 1 0 0 0"]),
 ("missing_refund","0 0 0 1 0 0\n",["1 1 0 0 0","1 0 0 0 0"]),
 ("capacity_ignores_existing_charge","0 1 2 0 1 6\n",["1 0 0 3 0","0 0 0 3 0"]),
]
def require(ok,why):
    if not ok:raise RuntimeError(why)
def execute(args,cwd,data=None):
    p=subprocess.run([str(x) for x in args],cwd=cwd,input=data,text=True,capture_output=True,timeout=120)
    require(p.returncode==0,f"execution failed {args}: {p.returncode} {p.stderr[:3000]} {p.stdout[:1000]}")
    if data is not None:require(not p.stderr,"unexpected runtime diagnostics: "+p.stderr[:1000])
    return p.stdout
def build(work,backend,prod,adapter):
    source=D/adapter
    exe=work/"receipt"
    if adapter=="adapter.cpp":
        execute(["g++","-std=c++20","-Wall","-Wextra","-Werror","-O2","-pthread","-I"+str(prod.parent),source,"-o",exe],work)
        return [exe]
    if adapter=="adapter.rs":
        execute(["rustc","--edition=2021","-D","warnings","-C","opt-level=3","-C","overflow-checks=yes",source,"-o",exe],work)
        return [exe]
    if adapter=="adapter.mjs":return ["node",source]
    if backend=="java":
        classes=work/"classes";classes.mkdir(exist_ok=True)
        execute(["javac","-Xlint:all","-Werror","-d",classes,prod,source],work)
        return ["java","-cp",classes,"ReceiptProductAdapter"]
    out=work/"net-out"
    execute(["dotnet","build",D/"ReceiptProduct.csproj","--no-incremental","-c","Release","-o",out,"--nologo"],work)
    return ["dotnet",out/"ReceiptProduct.dll"]
def rows(command,work,data,count):
    lines=execute(command,work,data).splitlines()
    require(len(lines)==count,"wrong row count")
    for row in lines:
        v=row.split(" ")
        require(len(v)==5 and all(x.isascii() and x.isdecimal() for x in v) and v[0] in ("0","1"),"malformed row: "+row)
    return lines
def main():
    require(len(sys.argv)==2 and sys.argv[1] in PROFILES,"backend argument")
    backend=sys.argv[1];p,adapter,oldcap,newcap=PROFILES[backend];prod=Path(p)
    sys.dont_write_bytecode=True
    spec=importlib.util.spec_from_file_location("oracle",ROOT/D/"oracle.py")
    oracle=importlib.util.module_from_spec(spec);spec.loader.exec_module(oracle)
    original=(ROOT/prod).read_text()
    adapter_source=(ROOT/D/adapter).read_text()
    require(adapter_source.count(oldcap)==2,"capacity fixture drift")
    with tempfile.TemporaryDirectory(prefix="receipt-accounting-") as tmp:
        work=Path(tmp)
        for rel in [prod,D/adapter]+([D/"ReceiptProduct.csproj"] if backend=="net" else []):
            (work/rel).parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(ROOT/rel,work/rel)
        # Keep existing eight-unit test unchanged; exercise a second capacity in disposable fixture.
        for cap in (8,4):
            (work/D/adapter).write_text(adapter_source if cap==8 else adapter_source.replace(oldcap,newcap))
            oracle.CAP=cap
            inputs=[];expected=[]
            for choices in itertools.product(range(8),repeat=4):
                ops=oracle.scenario(choices)
                inputs.append(" ".join(str(v) for op in ops for v in op))
                expected.extend(oracle.reference(ops))
            require(len(inputs)==4096 and len(expected)==147456,"census")
            cmd=build(work,backend,prod,adapter)
            actual=rows(cmd,work,"\n".join(inputs)+"\n",len(expected))
            require(actual==expected,f"baseline mismatch capacity={cap}")
            print(f"ACCOUNTING_BASELINE_PASS capacity={cap} traces=4096 transitions=147456",flush=True)
        # All targeted witnesses must pass the unmodified implementation first.
        for name,data,expected in WITNESSES:
            require(rows(cmd,work,data,len(expected))==expected,"bad baseline witness "+name)
        for (old,new),(name,data,expected) in zip(MUTATIONS[adapter],WITNESSES,strict=True):
            require(old!=new and original.count(old)==1,"mutation site drift "+name)
            (work/prod).write_text(original.replace(old,new,1))
            mutant=build(work,backend,prod,adapter)
            actual=rows(mutant,work,data,len(expected))
            require(actual!=expected,"undetected mutation "+name)
            print("ACCOUNTING_MUTANT_DETECTED "+name,flush=True)
        require((ROOT/prod).read_text()==original,"source checkout modified")
    print("RECEIPT_ACCOUNTING_MUTATIONS_PASS baselines=2 traces=8192 transitions=294912 witnesses=3 mutants=3 HOST_ONLY")
if __name__=="__main__":main()
