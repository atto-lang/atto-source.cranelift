#!/usr/bin/env python3
"""Fail-closed replay of every pinned abstract SMT model; not a guest proof."""
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1] / "verification" / "formal"


def main():
    expected = json.loads((ROOT / "expected.json").read_text(encoding="utf-8"))
    actual = {p.name for p in ROOT.glob("*.smt2")}
    if not expected or set(expected) != actual:
        raise SystemExit(f"formal manifest mismatch: {set(expected) ^ actual}")
    total_unsat = total_sat = 0
    for name, row in sorted(expected.items()):
        path = ROOT / name
        if path.is_symlink() or not path.is_file():
            raise SystemExit(f"invalid model: {name}")
        data = path.read_bytes()
        digest = hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest()
        if digest != row["blob"]:
            raise SystemExit(f"model blob mismatch: {name}: {digest}")
        if type(row["unsat"]) is not int or type(row["sat"]) is not int or min(row["unsat"], row["sat"]) < 1:
            raise SystemExit(f"missing proof or nonvacuity controls: {name}")
        want = row.get("outcomes", ["unsat"] * row["unsat"] + ["sat"] * row["sat"])
        if (not isinstance(want, list) or any(x not in ("unsat", "sat") for x in want)
                or want.count("unsat") != row["unsat"] or want.count("sat") != row["sat"]):
            raise SystemExit(f"invalid ordered model outcomes: {name}")
        result = subprocess.run(["z3", "-smt2", str(path)], text=True, capture_output=True, timeout=60, check=False)
        if result.returncode or result.stderr.strip() or result.stdout.splitlines() != want:
            raise SystemExit(f"formal failure: {name}: {result.returncode}: {result.stdout!r} {result.stderr!r}")
        total_unsat += row["unsat"]
        total_sat += row["sat"]
        print(f"FORMAL_MODEL_PASS {name} unsat={row['unsat']} sat={row['sat']} blob={digest}")
    print(f"FORMAL_MODEL_SUITE_PASS models={len(expected)} unsat={total_unsat} sat={total_sat}")


if __name__ == "__main__":
    main()
