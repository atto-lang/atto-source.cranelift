from pathlib import Path
import subprocess
import hashlib
import sys

path = Path(__file__).resolve().with_name('PhysicalReceiptAccountingInduction.smt2')
data = path.read_bytes()
expected_sha = '01344bb3338c21d6270051920912a97db76a0e2d'
actual = hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()
if actual != expected_sha:
    raise RuntimeError(f'Unexpected Git blob {actual}')
source = data.decode('utf-8')
expected = ['unsat']*8 + ['sat']*5
if len(sys.argv) > 2:
    raise RuntimeError('usage: verify_physical_receipt_mutations.py [z3]')
solver = sys.argv[1] if len(sys.argv) > 1 else 'z3'

def solve(s):
    p = subprocess.run([solver, '-in', '-smt2'], input=s, text=True, capture_output=True, check=True, timeout=30)
    out = p.stdout.splitlines()
    if p.stderr or len(out) != 13 or any(v not in ('sat','unsat') for v in out):
        raise RuntimeError((p.stderr, out))
    return out

mutants = [
    ('complete_without_finishing', '(owner s) true failure (delivered s)', '(owner s) false failure (delivered s)', 2),
    ('drop_callback_credit', '(bad s) true (ite (= (owner s) 0) (err s) (credit s))', '(bad s) true (ite (= (owner s) 0) 0 (credit s))', 3),
    ('duplicate_snapshot_credit', '(bad s) true (ite (= (owner s) 0) (err s) (credit s))', '(bad s) true (+ (credit s) (err s))', 3),
    ('retire_leaves_active', '(mk true (published s) (ite (= (owner s) 0) 2 (owner s))', '(mk true (published s) (owner s)', 4),
    ('publish_loses_snapshot_credit', '(ite (= (owner s) 2) (err s) (credit s))))', '(credit s)))', 5),
    ('publish_before_completion', '(and (retired s) (not (published s)) (=> (= (owner s) 2) (finished s))))', '(and (retired s) (not (published s))))', 5),
    ('callback_before_completion', '(and (finished s) (not (delivered s))))', '(not (delivered s)))', 3),
]
if solve(source) != expected:
    raise RuntimeError('baseline mismatch')
print('BASELINE 8 UNSAT 5 SAT', actual)
for name, before, after, q in mutants:
    if source.count(before)!=1 or before==after or expected[q-1]!='unsat':
        raise RuntimeError(('invalid target', name, source.count(before)))
    result=solve(source.replace(before,after,1))
    if result[q-1]!='sat':
        raise RuntimeError(('undetected', name, q, result))
    print('MUTANT_DETECTED', name, 'obligation', q)
print('PASS 7 actual weakened definitions; abstract only')
