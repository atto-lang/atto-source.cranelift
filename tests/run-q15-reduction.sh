#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
model=formal/q15-reduction.smt2
source=tests/q15-simd-reference.c
test "$(git hash-object "$model")" = 695802814f2abb3f40d2581ecb4adc763cf60b2a
test "$(git hash-object "$source")" = 2d6d01ad16c4b5ed204bde84e2afbdfe10e93ebf
test "$(uname -m)" = x86_64
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
expected=$(printf 'sat\nunsat\nunsat\nunsat\nunsat\nsat\nsat\nsat\nsat\nunsat\nunsat\nsat')
observed=$(timeout 60 z3 -smt2 "$model")
printf '%s\n' "$observed"
test "$observed" = "$expected"
for cc in gcc clang; do
    for opt in 0 2; do
        "$cc" -std=c11 -msse2 -Wall -Wextra -Werror -O"$opt" "$source" -o "$work/ref"
        test "$("$work/ref")" = 'SIMD_REFERENCE_PASS checks=487144'
        echo "SIMD_REFERENCE_PASS $cc O$opt checks=487144"
    done
done
clang -std=c11 -msse2 -Wall -Wextra -Werror -O1 -g -fsanitize=address,undefined -fno-sanitize-recover=all "$source" -o "$work/ref"
test "$("$work/ref")" = 'SIMD_REFERENCE_PASS checks=487144'
echo 'SIMD_REFERENCE_PASS clang ASan/UBSan checks=487144'
gcc -std=c11 -msse2 -Wall -Wextra -Werror -O2 -DMUTANT_NAIVE_SIGN_EXTEND "$source" -o "$work/mutant"
set +e
"$work/mutant" > "$work/mutant.log" 2>&1
rc=$?
set -e
test "$rc" = 1
grep -qx 'FAIL check=1' "$work/mutant.log"
echo 'SIMD_MUTANT_DETECTED naive sign extension at check=1'
echo 'Q15_REDUCTION_REFERENCE_ONLY_PASS'
