#!/usr/bin/env python3
"""Replay actual STOP transition, terminal and ranking mutations."""
from pathlib import Path
import subprocess

MODEL = Path("formal/CarrierStopQuiescenceRank.smt2")
EXPECTED = ["unsat"] * 10 + ["sat"] * 7
MUTANTS = [
  [
    "premature_return",
    "(and (not (returned s)) (= (q s) 0) (= (d s) 0) (= t (return-own s)))",
    "(and (not (returned s)) (= (q s) 0) (= t (return-own s)))",
    1
  ],
  [
    "double_settle",
    "(and (> (d s) 0) (= t (settle-own s)))",
    "(and (>= (d s) 0) (= t (settle-own s)))",
    1
  ],
  [
    "exit_with_precheck",
    "(and (> (w s) (+ (r s) (p s))) (= t (exit s)))",
    "(and (> (w s) (r s)) (= t (exit s)))",
    1
  ],
  [
    "rank_ignores_return",
    "(p s) (ite (returned s) 0 1)))",
    "(p s)))",
    3
  ],
  [
    "physical_ignores_peer",
    "(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (o s) (w s) (p s)) 0))",
    "(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (w s) (p s)) 0))",
    4
  ],
  [
    "choose_exit_before_abandon",
    "(ite (> (p s) 0) (abandon s)",
    "(ite (> (p s) 0) (exit s)",
    8
  ]
]

def solve(data):
    p = subprocess.run(["z3", "-in", "-smt2"], input=data, text=True,
                       capture_output=True, check=True, timeout=60)
    out = p.stdout.splitlines()
    if p.stderr or len(out) != len(EXPECTED) or any(x not in ("sat", "unsat") for x in out):
        raise RuntimeError(f"invalid transcript {p.stderr!r} {out!r}")
    return out

def main():
    original = MODEL.read_text()
    if solve(original) != EXPECTED:
        raise RuntimeError("baseline mismatch")
    for name, old, new, query in MUTANTS:
        if original.count(old) != 1 or old == new or EXPECTED[query-1] != "unsat":
            raise RuntimeError(f"invalid mutation {name}")
        result = solve(original.replace(old, new, 1))
        if result[query-1] != "sat":
            raise RuntimeError(f"undetected mutation {name}: {result!r}")
        print(f"STOP_RANK_MUTANT_DETECTED {name} query={query}")
    print("STOP_RANK_MUTATION_PASS 10 UNSAT 7 SAT 6 MUTANTS ABSTRACT_ONLY")

if __name__ == "__main__":
    main()
