"""Mutation sensitivity for the abstract exact-length STOP theorem."""
from pathlib import Path
import subprocess

MODEL = Path(__file__).resolve().parents[1] / "formal/CarrierStopExactLength.smt2"
EXPECTED = ["unsat"] * 6 + ["sat"] * 2
MUTANTS = (
    ("bound_minus_one", "(+ A m (* 2 C) 1)", "(+ A m (* 2 C) 0)", 0),
    ("bound_plus_one", "(+ A m (* 2 C) 1)", "(+ A m (* 2 C) 2)", 2),
    ("drop_precheck_weight", "(+ (* 2 q) r d o w p u)", "(+ (* 2 q) r d o w u)", 4),
    ("stuck_precheck", "(- p 1) p))", "p p))", 4),
    ("incorrect_claim_rank", "(- R 2)", "(- R 1)", 5),
    ("drop_pending_return", "(+ (* 2 q) r d o w p u)", "(+ (* 2 q) r d o w p)", 2),
)


def solve(source):
    result = subprocess.run(
        ["z3", "-in", "-smt2"], input=source, text=True,
        capture_output=True, timeout=60, check=True,
    )
    out = result.stdout.splitlines()
    if result.stderr or len(out) != len(EXPECTED) or any(x not in ("sat", "unsat") for x in out):
        raise RuntimeError(f"Invalid solver transcript: {result.stderr!r} {out!r}")
    return out


def main():
    source = MODEL.read_text(encoding="utf-8")
    if solve(source) != EXPECTED:
        raise RuntimeError("Baseline mismatch")
    for name, old, new, query in MUTANTS:
        if source.count(old) != 1 or old == new or EXPECTED[query] != "unsat":
            raise RuntimeError(f"Invalid mutation: {name}")
        if solve(source.replace(old, new, 1))[query] != "sat":
            raise RuntimeError(f"Undetected mutation: {name}")
        print(f"STOP_LENGTH_MUTANT_DETECTED {name} query={query + 1}")
    print("STOP_LENGTH_MUTATION_PASS 6 UNSAT 2 SAT 6 MUTANTS ABSTRACT_ONLY")


if __name__ == "__main__":
    main()
