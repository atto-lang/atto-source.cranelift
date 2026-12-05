"""Execute independent altered startup transitions against the original obligations."""
from pathlib import Path
import subprocess

source = Path('formal/CarrierStartupRollbackInduction.smt2').read_text()


def solve(model):
    p = subprocess.run(['z3', '-in', '-smt2'], input=model, text=True,
                       capture_output=True, timeout=60, check=True)
    results = p.stdout.splitlines()
    if p.stderr or len(results) != 16 or any(x not in ('sat', 'unsat') for x in results):
        raise SystemExit('invalid solver transcript: ' + p.stdout + p.stderr)
    return results


baseline = solve(source)
if baseline != ['unsat'] * 8 + ['sat'] * 8:
    raise SystemExit('baseline mismatch')
mutations = (
    ('reserve-without-physical', '(debt s) (+ (physical s) 1)))', '(debt s) (physical s)))', 2),
    ('launch-retains-reservation', '(u s) 0 (+ (l s) 1)', '(u s) (r s) (+ (l s) 1)', 2),
    ('exit-without-debt-retirement', '(- (debt s) 1) (- (physical s) 1)', '(debt s) (- (physical s) 1)', 2),
    ('rollback-retains-physical', '(- (physical s) (r s))))', '(physical s)))', 7),
    ('rollback-retains-debt', '(- (debt s) (+ (u s) (r s)))', '(debt s)', 7),
    ('premature-publication', '(= (stage s) 1) (= (u s) 0) (= (r s) 0) (= t (publish s))', '(= (stage s) 1) (= (r s) 0) (= t (publish s))', 2),
    ('admit-after-stop', '(and (= (mode s) 0) (gate s))', '(gate s)', 4),
)
for name, old, new, query in mutations:
    if source.count(old) != 1 or old == new or baseline[query - 1] != 'unsat':
        raise SystemExit('invalid mutation: ' + name)
    if solve(source.replace(old, new))[query - 1] != 'sat':
        raise SystemExit('undetected mutation: ' + name)
    print('STARTUP_MUTANT_DETECTED', name, query)
print('STARTUP_MUTATION_PASS 8 UNSAT 8 SAT 7 MUTANTS')
