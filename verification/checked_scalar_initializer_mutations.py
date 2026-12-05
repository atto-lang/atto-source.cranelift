from pathlib import Path
import subprocess
source = Path('formal/CheckedScalarInitializerSequence.smt2').read_text()
def solve(model):
    p = subprocess.run(['z3', '-in', '-smt2'], input=model, text=True,
                       capture_output=True, timeout=60, check=True)
    result = p.stdout.splitlines()
    if p.stderr or len(result) != 16 or any(x not in ('sat', 'unsat') for x in result):
        raise SystemExit('invalid solver transcript: ' + p.stdout + p.stderr)
    return result
baseline = solve(source)
if baseline != ['unsat'] * 8 + ['sat'] * 8:
    raise SystemExit('baseline transcript mismatch')
mutants = [
    ('skip-trap', '(ite active (ite ssa-ok (- 1) k) first)', '(ite active (- 1) first)', 3),
    ('commit-overflow', '(ite ssa-ok (store b k w) b)', '(ite active (store b k w) b)', 8),
    ('wrong-destination', '(ite ssa-ok (store b k w) b)', '(ite ssa-ok (store b l w) b)', 4),
    ('replace-prior-trap', '(ite active (ite ssa-ok (- 1) k) first)', '(ite active (ite ssa-ok (- 1) k) k)', 7),
    ('wrong-right-operand', '(define-fun y () Int (raw sub (select b l) (select b r)))', '(define-fun y () Int (raw sub (select b l) (select b l)))', 4),
    ('no-wrap-correction', '(define-fun w () Int (wrap y))', '(define-fun w () Int y)', 1),
]
for name, old, new, query in mutants:
    if source.count(old) != 1 or old == new or baseline[query-1] != 'unsat':
        raise SystemExit('invalid mutation: ' + name)
    result = solve(source.replace(old, new))
    if result[query-1] != 'sat':
        raise SystemExit('undetected mutation: ' + name)
    print('CHECKED_SCALAR_MUTANT_DETECTED', name, query)
print('CHECKED_SCALAR_SEQUENCE_MUTATION_PASS 8 UNSAT 8 SAT 6 MUTANTS')
