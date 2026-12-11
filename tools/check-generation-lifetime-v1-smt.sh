#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp=$(mktemp)
trap 'rm -f "$tmp" "$tmp.answers"' EXIT
z3 -smt2 formal/GenerationLifetimeLedgerV1.smt2 | tee "$tmp"
awk '/^[OC][0-9]+ / { if (pending) exit 1; label=$1; pending=1; next }
     /^(sat|unsat)$/ { if (!pending) exit 1; print label, $0; pending=0; next }
     { exit 1 }
     END { if (pending) exit 1 }' "$tmp" > "$tmp.answers"
{
  for i in $(seq 1 12); do printf 'O%s unsat\n' "$i"; done
  for i in $(seq 1 6); do printf 'C%s sat\n' "$i"; done
} | diff -u - "$tmp.answers"
echo 'GENERATION_LIFETIME_V1_SMT_PASS obligations=12 controls=6'
