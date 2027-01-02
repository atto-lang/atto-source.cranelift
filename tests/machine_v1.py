"""Linux scalar export conformance. Run with common root, checker, compiler."""
import ctypes
from pathlib import Path
import re
import subprocess
import sys
import tempfile

common, checker, compiler = map(lambda s: Path(s).resolve(strict=True), sys.argv[1:])
sys.path.insert(0, str(common / "shared/state_machine_v1"))
from consume_test import positive, invalid_sources, inputs, expected, require

rows = inputs + [(0,0,0), (2**53+1,0,-2**63), (-2**63,1,2**63-1), (11,1,0)]
def invoke(source, tool=checker):
    return subprocess.run([compiler,"--machine-v1",tool],input=source.encode(),
                          capture_output=True,timeout=30)

def execute(root, name, source, args):
    result = invoke(source)
    require(result.returncode == 0 and result.stdout and not result.stderr, (name,result))
    artifact = root / (str(name)+".o")
    artifact.write_bytes(result.stdout)
    output = artifact.with_suffix(".so")
    subprocess.run(["cc","-shared","-fPIC",artifact,"-o",output],
                   check=True,timeout=30)
    entry = ctypes.CDLL(str(output)).entry
    entry.argtypes = [ctypes.c_int64]*len(args[0])
    entry.restype = ctypes.c_int64
    return [entry(*row) for row in args]

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    for i,(source,slot) in enumerate(positive):
        values = execute(root,i,source,rows)
        require(values == [expected(row,slot) for row in rows],(i,values))
    for n in range(1,5):
        params = ",".join(f"x{i}:int" for i in range(n))
        source = f"""define state_machine Value as
            initial state Start {{ int v; }}
            terminal state Done {{ int v; }}
            transition finish: Start -> Done;
        end
        fnc main({params}):int {{
            const owner = Value.Start(x{n-1});
            const done = Value.finish(take! owner);
            return done.v;
        }}"""
        args = [tuple(range(n)), (0,)*(n-1)+(-2**63,)]
        require(execute(root,"arity"+str(n),source,args) == [n-1,-2**63],n)
    invalid = list(invalid_sources())
    for i,(source,code) in enumerate(invalid):
        result = invoke(source)
        diag = re.fullmatch(rb"E_SM_"+code.encode()+rb" at byte ([0-9]+)\n?",result.stderr)
        require(result.returncode == 1 and not result.stdout and diag and
                int(diag[1]) <= len(source.encode()),(i,code,result))
    fake = root/"bad-checker"
    for bad in ["1 z0","1 p0 p0","2 p2","1 p0;","1 p0"+" p0 z0"*64,"1 "+"p0"*260]:
        fake.write_text("#!/bin/sh\necho 'atto.scalar.projection.v1 "+bad+"'\n")
        fake.chmod(0o700)
        result = invoke(positive[0][0],fake)
        require(result.returncode and not result.stdout and b"E_MACHINE_PROJECTION" in result.stderr,bad)
print(len(positive)*len(rows),"results, 8 arity checks,",len(invalid),"rejections, 6 malformed replies")
