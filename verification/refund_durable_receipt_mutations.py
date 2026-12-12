#!/usr/bin/env python3
"""Replay durable-refund obligations against four independently weakened models."""
import hashlib
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
MODEL = ROOT / "formal/RefundDurableReceipt.smt2"
EXPECTED_BLOB = "1e1b4e6ab709061ad08e10b465edcdd35c63da7e"
BASELINE = ["unsat"] * 8 + ["sat"] * 3
MUTANTS = (
    ("duplicate-refund", b"(not receipt)))", b"true))", 2),
    ("split-receipt", b"(or receipt apply)", b"receipt", 1),
    ("premature-ack", b"(and (= op 1) auth receipt)", b"(and (= op 1) auth)", 4),
    ("refund-on-fault", b"(not pre-fault)", b"true", 3),
)


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def solve(model):
    result = subprocess.run(
        ["z3", "-in", "-smt2"], input=model, capture_output=True,
        timeout=60, check=True,
    )
    require(not result.stderr, result.stderr)
    lines = result.stdout.decode("ascii").splitlines()
    require(len(lines) == len(BASELINE) and all(x in ("sat", "unsat") for x in lines), lines)
    return lines


def main():
    model = MODEL.read_bytes()
    blob = hashlib.sha1(f"blob {len(model)}\0".encode("ascii") + model).hexdigest()
    require(blob == EXPECTED_BLOB, ("model identity", blob))
    require(solve(model) == BASELINE, "baseline obligations or covers failed")
    for name, old, new, index in MUTANTS:
        require(model.count(old) == 1, (name, "mutation must target exactly one site"))
        require(BASELINE[index] == "unsat", (name, "invalid negative control"))
        lines = solve(model.replace(old, new))
        require(lines[index] == "sat", (name, "mutation survived", lines))
        print(f"REFUND_MUTANT_DETECTED {name} query={index + 1}", flush=True)
    print("REFUND_MUTATION_PASS 4/4", flush=True)


if __name__ == "__main__":
    main()
