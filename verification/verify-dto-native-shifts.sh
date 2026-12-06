#!/usr/bin/env bash
set -euo pipefail
compiler="$(realpath "$1")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git init -q "$tmp/db"
git -C "$tmp/db" fetch --no-tags --depth=1 https://github.com/atto-lang/atto-db.git 365a48e29204a246269ae40ba5bf86324998ec7d
git -C "$tmp/db" checkout --detach FETCH_HEAD
test "$(git -C "$tmp/db" rev-parse HEAD)" = 365a48e29204a246269ae40ba5bf86324998ec7d
python3 "$tmp/db/reference/dto_wire_byte_guests.py" "$tmp/db/fixtures/dto-wire-v1.tsv" "$tmp/guests"
declare -A seen=()
count=0
while IFS=$'\t' read -r name expected; do
  [[ "$name" =~ ^[a-zA-Z0-9_-]+\.atto$ && "$expected" =~ ^[0-9]+$ && -z "${seen[$name]+present}" ]]
  seen[$name]=1
  actual="$(timeout 10 "$compiler" run "$tmp/guests/$name")"
  test "$actual" = "$expected"
  printf 'DTO_CRANELIFT_BYTE %s %s\n' "$name" "$actual"
  count=$((count+1))
done < "$tmp/guests/manifest.tsv"
test "$count" -eq 84
# Use source-dependent helper inputs, exact i64 output, and a separate
# mathematical Python oracle (not Cranelift or Rust shift semantics).
python3 - "$compiler" "$tmp" <<'PY'
import pathlib, subprocess, sys
compiler, temp = sys.argv[1:]
file = pathlib.Path(temp) / "shift.atto"
mask = (1 << 64)-1
def signed(x):
    x &= mask
    return x if x < (1 << 63) else x - (1 << 64)
def run(body):
    file.write_text(body)
    return subprocess.run([compiler,"run",str(file)],capture_output=True,text=True,timeout=10)
count = 0
for op in (">>>","ashr","<<<"):
    for n in (-(1<<63),-214,-1,0,1,42,(1<<63)-1):
        for k in range(64):
            expected = signed((n & mask) >> k if op == ">>>" else n >> k if op == "ashr" else n << k)
            p=run(f"fnc s(int n, int k): int {{ return n {op} k; }}\npub fnc main(): int {{ return s({n},{k}); }}\n")
            if p.returncode or p.stdout.strip() != str(expected):
                raise SystemExit(f"shift mismatch: {op} {n} {k}: {p.returncode} {p.stdout!r} {p.stderr!r} expected {expected}")
            count+=1
        for k in (-1,64,65,-(1<<63),(1<<63)-1):
            p=run(f"fnc s(int n, int k): int {{ return n {op} k; }}\npub fnc main(): int {{ return s({n},{k}); }}\n")
            if not p.returncode or p.stdout.strip() or not p.stderr.strip():
                raise SystemExit(f"invalid shift not rejected: {op} {n} {k}")
            count+=1
for expr,expected in [("1+2 <<< 3",24),("(-1 >>> 1) & 255",255),("(-8 ashr 1)",-4)]:
    p=run(f"pub fnc main(): int {{ return {expr}; }}")
    if p.returncode or p.stdout.strip()!=str(expected):
        raise SystemExit(f"single main mismatch {expr}: {p.stderr}")
for condition in ("1 eq 1","(1 eq 1)","(1 eq 1) && (2 eq 2)"):
    p=run(f"pub fnc main(): int {{ if {condition} then return 42; fi return 7; }}")
    if p.returncode or p.stdout.strip()!="42":
        raise SystemExit(f"conditional mismatch {condition}: {p.stderr}")
for expr in ("1 >> 2","1 << 2","1 > > > 2","true >>> 2","1 >>> false","1 >>> 1.0","1 >>>> 2"):
    p=run(f"pub fnc main(): int {{ return {expr}; }}")
    if not p.returncode or p.stdout.strip():
        raise SystemExit(f"unexpected admission: {expr}")
print("DTO_CRANELIFT_SHIFT_PASS dynamic=",count,"positive=6 negative=7")
assert count==1449
PY
