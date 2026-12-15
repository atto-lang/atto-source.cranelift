"""Replay abstract partition bounds with actual solver and targeted mutations."""
import hashlib
from pathlib import Path
import subprocess

p = Path(__file__).with_name("partition-address.smt2")
data = p.read_bytes()
assert hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest() == "51b7d2125c61c1b476593eb2417a8295201ae709"
model = data.decode("utf-8")

def evaluate(src):
    r = subprocess.run(["z3", "-in", "-smt2"], input=src, text=True,
                       capture_output=True, check=True, timeout=60)
    out = r.stdout.splitlines()
    if r.stderr or len(out) != 12 or any(s not in ("sat", "unsat") for s in out):
        raise RuntimeError(f"Invalid solver output: {out!r}, {r.stderr}")
    return out

expected = ["sat"] + ["unsat"] * 6 + ["sat"] * 5
out = evaluate(model)
print("\n".join(out))
if out != expected:
    raise RuntimeError(f"Unexpected baseline: {out}")
mutants = [
    ("drop-disjointness", "(or (<= (+ a bytes) b) (<= (+ b bytes) a))", "true", 3),
    ("partial-vector-load", "(<= (+ (* 8 v) 8) n)", "(< (* 8 v) n)", 2),
    ("inclusive-left-partition", "(and (<= 0 i) (< i k)) (and (<= k i) (< i n))", "(and (<= 0 i) (<= i k)) (and (<= k i) (< i n))", 4),
    ("drop-end-capacity", "(<= (+ a bytes) bound)", "(< a bound)", 1),
]
for name, old, new, i in mutants:
    if model.count(old) != 1 or expected[i] != "unsat":
        raise RuntimeError(f"Invalid mutation: {name}")
    result = evaluate(model.replace(old, new, 1))
    if result[i] != "sat":
        raise RuntimeError(f"Surviving mutant: {name}: {result}")
    print(f"MUTANT_DETECTED {name} obligation={i}")
print("PARTITION_ADDRESS_MATH_ONLY_PASS 6 properties, 1 consistency, 5 witnesses, 4 mutants")
