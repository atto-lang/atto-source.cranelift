#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
model=formal/q15-accumulator-refinement.smt2
source=tests/q15-accumulator-reference.c
[[ $(git hash-object "$model") == 88079eeed14a0c97443bb7b0c62fb8cae76ecb89 ]]
[[ $(git hash-object "$source") == 69cdbd13303c74390f3d8def230ccf0d179bd393 ]]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
solver=${Z3:-z3}
run_solver() {
    local output
    output=$(timeout 120 "$solver" -smt2 "$1")
    [[ "$output" == "$2" ]] || { printf 'Unexpected solver output for %s:\n%s\n' "$1" "$output" >&2; exit 1; }
    printf 'SOLVER_PASS %s\n' "$(basename "$1")"
}
run_solver "$model" "$(printf 'sat\nunsat\nunsat\nunsat\nunsat\nunsat\nunsat\nsat\nsat\nsat')"
sed 's/(- 1073709056)/(- 1073709055)/' "$model" > "$work/min.smt2"
sed 's/1073741824/1073741823/' "$model" > "$work/max.smt2"
sed 's/(prefix (+ n 1) (+ s t))/(prefix (+ n 2) (+ s t))/' "$model" > "$work/increment.smt2"
sed 's/(prefix n s) (< n 65536) (i16 x)/(prefix n s) (<= n 65536) (i16 x)/' "$model" > "$work/count.smt2"
run_solver "$work/min.smt2" "$(printf 'sat\nsat\nunsat\nunsat\nunsat\nunsat\nunsat\nsat\nsat\nsat')"
run_solver "$work/max.smt2" "$(printf 'sat\nsat\nunsat\nunsat\nunsat\nunsat\nunsat\nsat\nsat\nunsat')"
run_solver "$work/increment.smt2" "$(printf 'sat\nunsat\nunsat\nsat\nunsat\nunsat\nunsat\nsat\nsat\nsat')"
run_solver "$work/count.smt2" "$(printf 'sat\nunsat\nunsat\nunsat\nunsat\nunsat\nsat\nsat\nunsat\nsat')"
for compiler in gcc clang; do
    for opt in 0 2; do
        "$compiler" -std=c11 -Wall -Wextra -Werror -O"$opt" "$source" -o "$work/ref"
        [[ $("$work/ref") == 'Q15_REFERENCE_PASS checks=3866660' ]]
        echo "REFERENCE_PASS $compiler O$opt checks=3866660"
    done
done
clang -std=c11 -Wall -Wextra -Werror -O1 -g -fsanitize=address,undefined -fno-sanitize-recover=all "$source" -o "$work/ref"
[[ $("$work/ref") == 'Q15_REFERENCE_PASS checks=3866660' ]]
echo 'REFERENCE_PASS clang ASan/UBSan checks=3866660'
sed 's/const int32_t product = x\*y;/const int32_t product = (int16_t)(x*y);/' "$source" > "$work/narrow.c"
sed 's/a->n == 65536 || //' "$source" > "$work/count.c"
sed 's/ || a->n+b.n > 65536//' "$source" > "$work/combine.c"
sed 's/!i16(x) || !i16(y)/!i16(x) || y < -32768 || y > 32768/' "$source" > "$work/operand.c"
for m in narrow count combine operand; do
    gcc -std=c11 -Wall -Wextra -Werror -O2 "$work/$m.c" -o "$work/mutant"
    if "$work/mutant" > "$work/$m.log" 2>&1; then echo "SURVIVING_MUTANT $m" >&2; exit 1; fi
    grep -q '^FAIL:' "$work/$m.log"
    printf 'COMPILED_MUTANT_DETECTED %s: ' "$m"
    cat "$work/$m.log"
done
echo 'Q15_ACCUMULATOR_REFERENCE_ONLY_PASS'
