#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
test "$(git hash-object finish.smt2)" = 39567e3fc1f4ef88e1a2720d7700c4236c424d45
test "$(git hash-object reference.c)" = 9dbb88adaa4b40fac2186b5226635ff66f99205b
python3 -I - <<'PY'
from pathlib import Path
import subprocess
s=Path('finish.smt2').read_text()
def replay(src):
    r=subprocess.run(['z3','-in','-smt2'],input=src,text=True,capture_output=True,check=True,timeout=60)
    out=r.stdout.splitlines()
    if r.stderr or len(out)!=10 or any(x not in ('sat','unsat') for x in out):
        raise RuntimeError((out,r.stderr))
    return out
expected=['sat']+['unsat']*5+['sat']*4
out=replay(s)
if out!=expected: raise RuntimeError(out)
print('\n'.join(out))
for tag,old,new,index in [
 ('no-bias','(ite (bvslt s zero) (bvadd s bias) s)','s',1),
 ('bias-plus-one','(bvadd s bias)','(bvadd s divisor)',1),
 ('logical-shift','(bvashr adjusted (_ bv15 64))','(bvlshr adjusted (_ bv15 64))',1),
 ('no-clamp','(clamp shifted)','shifted',3),
]:
    if s.count(old)!=1 or expected[index]!='unsat': raise RuntimeError(tag)
    if replay(s.replace(old,new,1))[index]!='sat': raise RuntimeError('surviving '+tag)
    print('MACHINE_FINISH_MODEL_MUTANT_DETECTED '+tag)
PY
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for cc in gcc clang; do
    for opt in 0 2; do
        "$cc" -std=c11 -Wall -Wextra -Werror -O"$opt" reference.c -o "$work/ref"
        test "$("$work/ref")" = 'MACHINE_FINISH_REFERENCE_PASS checks=1245192'
        echo "MACHINE_FINISH_REFERENCE_PASS $cc O$opt checks=1245192"
    done
done
clang -std=c11 -Wall -Wextra -Werror -O1 -g -fsanitize=address,undefined -fno-sanitize-recover=all reference.c -o "$work/ref"
test "$("$work/ref")" = 'MACHINE_FINISH_REFERENCE_PASS checks=1245192'
echo 'MACHINE_FINISH_REFERENCE_PASS clang ASan/UBSan checks=1245192'
for m in NO_BIAS BIAS_PLUS_ONE LOGICAL_SHIFT NO_CLAMP; do
    gcc -std=c11 -Wall -Wextra -Werror -O2 -DMUTANT_"$m" reference.c -o "$work/mutant"
    set +e
    "$work/mutant" >"$work/$m.log" 2>&1
    rc=$?
    set -e
    test "$rc" = 1
    grep -q '^FAIL ' "$work/$m.log"
    printf 'MACHINE_FINISH_COMPILED_MUTANT_DETECTED %s ' "$m"
    cat "$work/$m.log"
done
echo 'Q15_MACHINE_FINISH_REFERENCE_ONLY_PASS'
