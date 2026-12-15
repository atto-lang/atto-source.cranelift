#!/usr/bin/env python3
"""Exact abstract two-slot receipt identity replay; not runtime refinement."""
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[1]
source = (root / "formal/MultiPoolReceiptIdentityProduct.smt2").read_text()
expected = ["unsat"] * 12 + ["sat"] * 6

def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)

def solve(model):
    p = subprocess.run(["z3", "-in", "-smt2"], input=model, text=True,
                       capture_output=True, timeout=60)
    require(p.returncode == 0 and not p.stderr, f"solver failed: {p.returncode} {p.stderr}")
    rows = p.stdout.splitlines()
    require(len(rows) == len(expected) and all(x in ("sat", "unsat") for x in rows),
            "unexpected solver transcript: " + repr(rows))
    return rows

require(solve(source) == expected, "baseline mismatch")
guard = "(and a (= l tl) (= s ts) (= g tg))"
mutants = [
    ("ignore_ledger", guard, "(and a (= s ts) (= g tg))", (1, 2, 9)),
    ("ignore_slot", guard, "(and a (= l tl) (= g tg))", (1, 3, 9)),
    ("ignore_generation", guard, "(and a (= l tl) (= s ts))", (4, 10)),
    ("ignore_active", guard, "(and (= l tl) (= s ts) (= g tg))", (5,)),
    ("no_generation_advance", "(ite ok (bvadd g one) g)", "g", (7, 10)),
    ("update_on_denial", "(ite ok (bvadd g one) g)", "(bvadd g one)", (8, 9)),
    ("reserve_exhausted", "(and (not a) (distinct g maxgen))", "(not a)", (11,)),
    ("retain_active", "(and a (not ok))", "a", (12,)),
]
for name, old, new, obligations in mutants:
    require(old != new and source.count(old) == 1, "ambiguous mutation: " + name)
    rows = solve(source.replace(old, new))
    for i in obligations:
        require(expected[i-1] == "unsat" and rows[i-1] == "sat",
                f"mutation not detected: {name} obligation {i}")
    print("RECEIPT_IDENTITY_MUTANT", name, ",".join(map(str, obligations)))
print("RECEIPT_IDENTITY_PRODUCT_PASS 12 UNSAT 6 SAT 8 MUTANTS ABSTRACT_ONLY")
