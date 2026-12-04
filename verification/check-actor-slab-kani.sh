#!/usr/bin/env bash
set -euo pipefail
kani --version
root="$(cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$root"
cargo metadata --manifest-path verification/kani-slab/Cargo.toml --locked --offline --no-deps --format-version 1 >/dev/null
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
for h in offset_encoding_exact_domain word_decoding_exact_domain class_admission_and_minimality; do
  timeout 180 cargo kani --manifest-path verification/kani-slab/Cargo.toml --harness "$h" | tee "$work/$h"
  grep -q 'VERIFICATION:- SUCCESSFUL' "$work/$h"
  echo "KANI_ACTUAL_PASS $h"
done
for h in mutant_wrong_ref_word mutant_wrong_class_size; do
  rc=0
  timeout 180 cargo kani --manifest-path verification/kani-slab/Cargo.toml --harness "$h" > "$work/$h" 2>&1 || rc=$?
  cat "$work/$h"
  test "$rc" != 0 && test "$rc" != 124
  grep -q 'VERIFICATION:- FAILED' "$work/$h"
  grep -q 'assertion failed' "$work/$h"
  echo "KANI_MUTATION_DETECTED $h"
done
echo KANI_ACTUAL_SUMMARY proofs=3 mutation_controls=2
