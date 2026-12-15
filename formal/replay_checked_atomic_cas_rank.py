"""Exact transcript gate for conditional CAS retry ranking."""
from pathlib import Path
import subprocess
import sys
names = """rank_positive preserves_nonnegative_budgets all_admitted_steps_decrease_rank strong_retry_requires_interference zero_budgets_deny_retry terminal_does_not_consume_budget strong_has_no_spurious_budget_after_retry retry_budget_bound_induction interference_retry_feasible weak_spurious_retry_feasible mutation_free_retry_breaks_ranking mutation_budget_underflow unbounded_interference_not_ruled_out""".split()
expected = [item for i, n in enumerate(names) for item in (n, "unsat" if i < 8 else "sat")]
p = subprocess.run(["z3", "-smt2", str(Path(__file__).with_name("CheckedAtomicCasRetryRank.smt2"))], text=True, capture_output=True, timeout=60, check=True)
if p.stderr or p.stdout.splitlines() != expected:
    print(p.stdout, p.stderr, file=sys.stderr)
    raise RuntimeError("unexpected solver transcript")
print(p.stdout, end="")
print("CHECKED_ATOMIC_CAS_RANK_PASS 8 UNSAT 5 SAT CONDITIONAL_ONLY")
