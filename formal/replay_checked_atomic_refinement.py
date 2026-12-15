"""Fail-closed replay of named full-width proof obligations."""
from pathlib import Path
import subprocess
import sys
model = Path(__file__).with_name("checked_atomic_refinement.smt2")
expected = [(x, 'unsat') for x in '''add_guard_equivalence sub_guard_equivalence add_thresholds_defined sub_thresholds_defined accepted_add_exact accepted_sub_exact successful_add_cas_refines successful_sub_cas_refines overflow_add_observation_sound overflow_sub_observation_sound'''.split()] + [(x, 'sat') for x in '''add_omitted_negative_guard_mutation sub_omitted_negative_guard_mutation stale_add_store_mutation stale_sub_store_mutation overflow_observed_then_value_changes'''.split()]
print(subprocess.check_output(["z3", "--version"], text=True).strip())
p = subprocess.run(["z3", "-smt2", str(model)], capture_output=True, text=True, timeout=90, check=True)
want = [item for pair in expected for item in pair]
if p.stderr or p.stdout.splitlines() != want:
    print(p.stdout, p.stderr, file=sys.stderr)
    raise RuntimeError("unexpected solver transcript")
print(p.stdout, end="")
print("CHECKED_ATOMIC_REFINEMENT_PASS 10 UNSAT 5 SAT")
