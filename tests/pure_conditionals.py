#!/usr/bin/env python3
"""Run the shared Chapter 27 cases through the actual Cranelift CLI."""
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

fixture = json.loads((Path(__file__).parent / "fixtures/pure-conditionals-scalar-v1.json").read_text())
compiler = Path("target/debug/orescranelift").resolve()
with TemporaryDirectory() as tmp:
    source = Path(tmp) / "guest.atto"
    def invoke(mode, *args):
        return subprocess.run([compiler, mode, source, *map(str,args)], capture_output=True,
                              text=True, timeout=20)
    count = 0
    errors = []
    for case in fixture["cases"]:
        source.write_text(case["source"])
        ir = invoke("ir")
        if ir.returncode or not ir.stdout:
            errors.append((case["id"],ir.stderr[:220]))
            continue
        for x,want in zip(fixture["inputs"],case["expected"],strict=True):
            result = invoke("run",x)
            if want=="checked_overflow":
                ok = result.returncode==1 and not result.stdout and "overflow" in result.stderr.lower()
            else:
                ok = result.returncode==0 and result.stdout==f"{want}\n" and not result.stderr
            if not ok:
                errors.append((case["id"],x,want,result.returncode,result.stdout,result.stderr[:160]))
                break
            count += 1
    assert count==396, (count,errors)
    for expr in ["if 3 then 4 else 5 fi", "if false then 3 else 4, fi",
                 "if true then const int a=1; a else a fi",
                 "if true then 42 else sync task<int> { return 3; } fi",
                 "if true then 1 elif false then unknown else 0 fi",
                 "if true then 1 else set x=3; x fi"]:
        source.write_text("pub fnc main(int x):int{return "+expr+";}")
        rejection = invoke("ir")
        assert rejection.returncode == 1 and not rejection.stdout, (expr,rejection)
    for marker in ["", "do"]:
        source.write_text("pub fnc main(int x):int{if x < 0 do return 1; elif x eq 0 do return 2; else "
                          +marker+" return 3; fi}")
        for x,want in [(-1,1),(0,2),(1,3)]:
            r=invoke("run",x)
            assert r.returncode==0 and r.stdout.strip()==str(want),r
    print("396 JIT outcomes and 6 no-IR rejections passed")
