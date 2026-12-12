#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 -I - <<'PY'
from pathlib import Path
import subprocess
s=Path('pair.smt2').read_text()
def replay(src):
    r=subprocess.run(['z3','-in','-smt2'],input=src,text=True,capture_output=True,check=True,timeout=60)
    out=r.stdout.splitlines()
    if r.stderr or len(out)!=8 or any(x not in ('sat','unsat') for x in out): raise RuntimeError((out,r.stderr))
    return out
expected=['sat']+['unsat']*5+['sat']*2
out=replay(s)
if out!=expected: raise RuntimeError(out)
print('\n'.join(out))
for name,old,new,index in [
 ('narrow-first','(bvadd ((_ sign_extend 32) p) ((_ sign_extend 32) q))','((_ sign_extend 32) (bvadd p q))',1),
 ('unsigned-first','(bvadd ((_ sign_extend 32) p) ((_ sign_extend 32) q))','(bvadd ((_ zero_extend 32) p) ((_ sign_extend 32) q))',1),
]:
    # The exact wide definition occurs once, the commuted expression differs.
    if s.count(old)!=1 or replay(s.replace(old,new,1))[index]!='sat': raise RuntimeError(name)
    print('NEON_MODEL_MUTANT_DETECTED '+name)
PY
cc=aarch64-linux-gnu-gcc
for opt in 0 2; do
    "$cc" -std=c11 -march=armv8-a+simd -Wall -Wextra -Werror -static -O"$opt" reference.c -o "$work/ref"
    aarch64-linux-gnu-objdump -d "$work/ref" > "$work/dis"
    grep -Eq '\b(saddlp|sadalp)\b' "$work/dis"
    test "$(qemu-aarch64 "$work/ref")" = 'NEON_REFERENCE_PASS checks=487144'
    echo "NEON_REFERENCE_PASS GCC AArch64 QEMU O$opt checks=487144"
done
for m in NARROW UNSIGNED; do
    "$cc" -std=c11 -march=armv8-a+simd -Wall -Wextra -Werror -static -O2 -DMUTANT_"$m" reference.c -o "$work/mutant"
    set +e
    qemu-aarch64 "$work/mutant" > "$work/$m.log" 2>&1
    rc=$?
    set -e
    test "$rc" = 1
    grep -q '^FAIL pair' "$work/$m.log"
    printf 'NEON_COMPILED_MUTANT_DETECTED %s ' "$m"
    cat "$work/$m.log"
done
echo Q15_NEON_REFERENCE_ONLY_PASS
