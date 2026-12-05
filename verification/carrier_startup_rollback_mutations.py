#!/usr/bin/env python3
"""Mutate actual transition/authorization definitions, not the assertions."""
import pathlib
import subprocess
import tempfile

MODEL = pathlib.Path("formal/CarrierStartupRollbackInduction.smt2")
EXPECTED = ["unsat"] * 8 + ["sat"] * 8
MUTANTS = [
  [
    "reserve_without_physical",
    "(debt s) (+ (physical s) 1)))",
    "(debt s) (physical s)))",
    [
      2
    ]
  ],
  [
    "launch_keeps_reservation",
    "(u s) 0 (+ (l s) 1)",
    "(u s) 1 (+ (l s) 1)",
    [
      2
    ]
  ],
  [
    "exit_keeps_latch",
    "(- (debt s) 1) (- (physical s) 1)",
    "(debt s) (- (physical s) 1)",
    [
      2
    ]
  ],
  [
    "rollback_keeps_physical",
    "(- (physical s) (r s))))",
    "(physical s)))",
    [
      2,
      7
    ]
  ],
  [
    "rollback_keeps_latch",
    "(- (debt s) (+ (u s) (r s)))",
    "(debt s)",
    [
      2,
      7
    ]
  ],
  [
    "publish_before_ready",
    "(and (= (stage s) 1) (= (u s) 0) (= (r s) 0) (= t (publish s)))",
    "(and (= (stage s) 1) (= t (publish s)))",
    [
      2
    ]
  ],
  [
    "admit_after_stop",
    "(and (= (mode s) 0) (gate s)))",
    "(gate s))",
    [
      4
    ]
  ],
  [
    "admit_before_ready",
    "(and (= (mode s) 0) (gate s)))",
    "(= (mode s) 0))",
    [
      3
    ]
  ],
  [
    "publish_with_unattempted",
    "(and (= (stage s) 1) (= (u s) 0) (= (r s) 0) (= t (publish s)))",
    "(and (= (stage s) 1) (= (r s) 0) (= t (publish s)))",
    [
      2
    ]
  ],
  [
    "publish_with_reserved",
    "(and (= (stage s) 1) (= (u s) 0) (= (r s) 0) (= t (publish s)))",
    "(and (= (stage s) 1) (= (u s) 0) (= t (publish s)))",
    [
      2
    ]
  ]
]

def solve(path):
    p = subprocess.run(["z3", "-smt2", str(path)], text=True,
                       capture_output=True, timeout=60, check=True)
    out = p.stdout.splitlines()
    if p.stderr or len(out) != len(EXPECTED) or any(x not in ("sat", "unsat") for x in out):
        raise RuntimeError(f"invalid solver transcript: {p.stderr!r} {out!r}")
    return out

def main():
    original = MODEL.read_text()
    if solve(MODEL) != EXPECTED:
        raise RuntimeError("baseline changed")
    with tempfile.TemporaryDirectory(prefix="startup-rollback-") as td:
        for name, old, new, queries in MUTANTS:
            if original.count(old) != 1 or old == new or any(EXPECTED[q-1] != "unsat" for q in queries):
                raise RuntimeError(f"invalid mutation {name}")
            target = pathlib.Path(td) / (name + ".smt2")
            target.write_text(original.replace(old, new))
            result = solve(target)
            if any(result[q-1] != "sat" for q in queries):
                raise RuntimeError(f"undetected mutation {name}")
            print(f"STARTUP_ROLLBACK_MUTANT_DETECTED {name} queries={queries}")
    print("STARTUP_ROLLBACK_MUTATION_PASS 10 MUTANTS 12 TARGETED QUERIES 16 BASELINE ABSTRACT_ONLY")

if __name__ == "__main__":
    main()
