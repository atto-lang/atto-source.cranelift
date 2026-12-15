#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
test "$(git hash-object q15-wasm.c)" = 566f4902a20b46213f541bf50ba350b9278eb836
test "$(git hash-object test.mjs)" = 77ce1318652b33501293c6b3a12050d3a78b6e4b
test "$(git hash-object tail-coverage.smt2)" = b327b45c88aeb32d7545622e4c49d716db8a7b99
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
expected=$(printf 'sat\nunsat\nunsat\nunsat\nunsat\nunsat\nsat\nsat')
observed=$(timeout 30 z3 -smt2 tail-coverage.smt2)
test "$observed" = "$expected"
printf '%s\n' "$observed"
flags=(--target=wasm32 -msimd128 -Wall -Wextra -Werror -nostdlib -Wl,--no-entry -Wl,--export-memory)
for opt in 0 2; do
  clang "${flags[@]}" -O"$opt" q15-wasm.c -o "$work/ref.wasm"
  test "$(node test.mjs "$work/ref.wasm")" = 'WASM_SIMD_REFERENCE_PASS checks=135942'
  echo "WASM_SIMD_REFERENCE_PASS O$opt checks=135942"
done
for m in NARROW TAIL; do
  clang "${flags[@]}" -O2 -DMUTANT_"$m" q15-wasm.c -o "$work/mutant.wasm"
  set +e
  node test.mjs "$work/mutant.wasm" >"$work/$m.log" 2>&1
  rc=$?
  set -e
  test "$rc" = 1
  case "$m" in NARROW) grep -q 'AssertionError.*dot positive overflow pair n=8' "$work/$m.log";; TAIL) grep -q 'AssertionError.*dot tail n=1' "$work/$m.log";; esac
  echo "WASM_MUTANT_DETECTED $m"
done
echo 'Q15_WASM_SIMD_REFERENCE_ONLY_PASS'
