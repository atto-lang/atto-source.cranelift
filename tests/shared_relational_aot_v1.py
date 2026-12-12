"""Pinned shared core plus explicitly flattened entries; real object emission and native execution."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent / "fixtures/shared-relational-v1"
PINS = {
    "stdlib/core/query_bounds.atto": "63d1c659e49967777fc6ff0240699d4c6fabf578",
    "conformance/relational/query_bounds.atto": "2b65b253e6ab249231bde83584d955d17818a961",
    "stdlib/core/query_truth.atto": "f9259c61f9197140144c6b56bd97613ff06ae1af",
    "conformance/relational/query_truth.atto": "5c740cb9201571ee90139c2a7967cb8ff58208f0",
    "stdlib/core/query_range.atto": "fc7ba6d56993570295563d22d3ba428ed8447146",
    "conformance/relational/query_range.atto": "ce2d82cb1bf6a278bcf83b364215f7705983bb43"
}
CASES = [["query_bounds","query"],["query_truth","truth"],["query_range","ranges"]]
DRIVER = r"""
#include <stdint.h>
#include <stdio.h>
#include <inttypes.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    int64_t value=-1;
    if (oreslang_scalar_entry(0,0,0,0,&value)!=0) return 2;
    printf("%" PRId64 "\n",value);
    return 0;
}
"""

def load(path):
    data = (ROOT / path).read_bytes()
    actual = hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()
    if actual != PINS[path]:
        raise RuntimeError("shared source drift: " + path)
    return data.decode("utf-8", errors="strict")

def run(argv, timeout=60):
    result = subprocess.run(argv, capture_output=True, timeout=timeout)
    if result.returncode or result.stderr:
        raise RuntimeError(f"{argv[0]} failed: {result.stderr[-3000:]!r}")
    return result.stdout

def main():
    compiler = str(Path(sys.argv[1]).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="atto-rel-cranelift-") as temp:
        work = Path(temp)
        driver = work / "driver.c"
        driver.write_text(DRIVER)
        for name, alias in CASES:
            core_path = f"stdlib/core/{name}.atto"
            core, entry = load(core_path), load(f"conformance/relational/{name}.atto")
            header = f'import module {alias} from "{core_path}";\n'
            if not entry.startswith(header):
                raise RuntimeError("unexpected import header")
            body = entry[len(header):]
            if "import" in body or alias + "." not in body:
                raise RuntimeError("fixture not closed")
            src = work / f"{name}.atto"
            src.write_text(core + "\n" + body.replace(alias + ".", ""))
            obj = work / f"{name}.o"
            obj.write_bytes(run([compiler, "emit-object", str(src)]))
            if b"REL" not in run(["readelf", "-h", str(obj)]):
                raise RuntimeError("not a relocatable object")
            for opt in ("-O0", "-O2"):
                exe = work / f"{name}{opt}"
                run(["clang", opt, "-Wall", "-Wextra", "-Werror", str(driver), str(obj), "-o", str(exe)])
                if run([str(exe)],10) != b"0\n":
                    raise RuntimeError("incorrect guest result")
                print(f"RELATIONAL_CRANELIFT_AOT_PASS {name} {opt}")
        for i, call in enumerate(("query_row_valid(true,0)", "query_row_valid(0)")):
            bad = work / f"bad{i}.atto"
            bad.write_text(load("stdlib/core/query_bounds.atto") + "\npub fnc main() -> int { if " + call + " then return 1; fi return 0; }")
            r = subprocess.run([compiler,"emit-object",str(bad)], capture_output=True, timeout=60)
            if r.returncode <= 0 or r.stdout or not r.stderr:
                raise RuntimeError("invalid source did not reject without object")
        print("RELATIONAL_CRANELIFT_AOT_PASS positive=6 negative=2")

if __name__ == "__main__":
    main()
