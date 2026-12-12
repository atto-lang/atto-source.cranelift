"""Actual linked Cranelift JIT and native object execution; no host fallback."""
from pathlib import Path
import subprocess
import sys
import tempfile

compiler = Path(sys.argv[1]).resolve()
dto = Path(sys.argv[2]).resolve()

def invoke(args, *, expect=0):
    r = subprocess.run([str(x) for x in args], capture_output=True, text=True, timeout=30)
    if r.returncode != expect:
        raise RuntimeError((args, r.returncode, r.stdout, r.stderr))
    return r.stdout

def literal(n):
    return "(-9223372036854775807 - 1)" if n == -(1 << 63) else str(n)

with tempfile.TemporaryDirectory() as d:
    tmp = Path(d)
    src = tmp / "guest.atto"
    obj = tmp / "guest.o"
    exe = tmp / "guest"
    driver = tmp / "driver.c"
    driver.write_text("""
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(int argc,char **argv) {
    if(argc!=3) return 2;
    int64_t out[3]={1234,5678,9012};
    int32_t status=oreslang_scalar_entry(0,0,0,0,&out[1]);
    int32_t want=(int32_t)strtol(argv[1],0,10);
    int64_t value=(int64_t)strtoll(argv[2],0,10);
    if(status!=want || out[0]!=1234 || out[2]!=9012 ||
       out[1]!=(want ? 5678 : value)) return 1;
    puts("CRANELIFT_AOT_PASS");
    return 0;
}
""")
    def run(source, expected, status=0):
        src.write_text(source)
        if status:
            r = subprocess.run([str(compiler),"run",str(src)],capture_output=True,text=True,timeout=30)
            assert r.returncode != 0 and not r.stdout and "E_SHIFT_DISTANCE" in r.stderr, (r.returncode,r.stdout,r.stderr)
        else:
            assert invoke([compiler,"run",src]).strip() == str(expected)
        # Compile the same source into a real object and call its public ABI.
        r = subprocess.run([str(compiler),"emit-object",str(src)],capture_output=True,timeout=30)
        assert r.returncode == 0 and r.stdout.startswith(b"\x7fELF"),r.stderr
        obj.write_bytes(r.stdout)
        invoke(["cc","-std=c11","-O2",driver,obj,"-o",exe])
        assert invoke([exe,status,expected]).strip() == "CRANELIFT_AOT_PASS"

    invoke([sys.executable,dto/"reference/dto_wire_byte_guests.py",dto/"fixtures/dto-wire-v1.tsv",tmp/"corpus"])
    manifest=(tmp/"corpus/manifest.tsv").read_text().splitlines()
    assert len(manifest)==84 and len(set(manifest))==84
    for line in manifest:
        name, expected=line.split("\t")
        run((tmp/"corpus"/name).read_text(),int(expected))
        print("DTO_CRANELIFT_BYTE",name,"JIT_AOT_PASS",flush=True)
    mask=(1<<64)-1
    def signed(n):
        n &= mask
        return n if n < 1<<63 else n-(1<<64)
    matrix=0
    for op in ("<<<",">>>","ashr"):
        for n in (-(1<<63),-214,-1,0,1,127,255,1<<32,(1<<63)-1):
            for k in (0,1,7,8,31,32,56,63,-1,64,65,-(1<<63),(1<<63)-1):
                source=f"fnc shift(int n, int k): int {{ return n {op} k; }}\npub fnc main(): int {{ return shift({literal(n)}, {literal(k)}); }}\n"
                if not 0<=k<64:
                    run(source,0,9)
                else:
                    expected=signed(n<<k) if op=="<<<" else signed((n&mask)>>k) if op==">>>" else n>>k
                    run(source,expected)
                matrix+=1
        print("CRANELIFT_SHIFT_MATRIX",op,"117 JIT_AOT_PASS",flush=True)
    for cond in ("1 eq 1","(1 eq 1)","(1 eq 1) && (2 eq 2)"):
        run(f"pub fnc main(): int {{ if {cond} then return 42; fi return 7; }}",42)
    # Lazy branch must not execute a failing shift. Both branches typechecked.
    run("fnc shift(int n, int k): int { return n >>> k; }\npub fnc main(): int { if true then return 42; fi return shift(1,64); }",42)
    for tail in ("true >>> 1","1 ashr false","1 >> 1","1 > > > 1"):
        src.write_text(f"fnc shift(): int {{ return {tail}; }}\npub fnc main(): int {{ return shift(); }}")
        r=subprocess.run([str(compiler),"check",str(src)],capture_output=True,text=True,timeout=30)
        assert r.returncode != 0 and not r.stdout and r.stderr,(tail,r)
    assert matrix==351
    print("DTO_CRANELIFT_SHIFT_PASS bytes=84 matrix=351 conditionals=4 denials=4 modes=JIT,AOT",flush=True)
