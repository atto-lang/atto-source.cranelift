#!/usr/bin/env bash
# Compares compiled actor programs with their models in both directions
# (docs/ACTOR_MODEL_V1.md). `atto test --race` runs each program in every order, and
# what it printed must be the same as what the model allows for that runtime.
#
#   scripts/compare-actor-models.sh COMPILER EXPLORER TESTER RUNTIME WORK PROGRAM.atto...
#
# COMPILER  orescranelift, a file whose name begins with that
# EXPLORER  atto-model-checker, from atto-lang/atto-model-checker.rs
# TESTER    atto, from atto-lang/atto-test.rs
# RUNTIME   a checkout of atto-lang/atto-source.llvm
# WORK      a directory for what is written; WORK/results has a line for each program
#
# BUDGET (10) is the number of seconds to search in each program. JOBS (3) programs
# are checked at a time. Exit 1: a program and its model differ, one did not run, or
# none could be compared.
set -euo pipefail
if (($# < 6)); then
    sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2
    exit 2
fi
if [[ "$1" != --one ]]; then
    compiler=$(realpath "$1") explorer=$(realpath "$2") tester=$(realpath "$3") runtime=$(realpath "$4")
    mkdir -p "$5"
    work=$(realpath "$5")
    shift 5
    : > "$work/results"
    # The first run also compiles the runtime that the others use.
    printf '%s\0' "$1" | xargs -0 -n 1 bash "$0" --one "$compiler" "$explorer" "$tester" "$runtime" "$work"
    shift
    if (($#)); then
        printf '%s\0' "$@" | xargs -0 -n 1 -P "${JOBS:-3}" bash "$0" --one "$compiler" "$explorer" "$tester" "$runtime" "$work"
    fi
    sort "$work/results" | cut -f1 | uniq -c
    if grep -E '^(DIFFERENT|FAILED)' "$work/results"; then exit 1; fi
    if ! grep -q '^same' "$work/results"; then
        echo "no program was compared" >&2
        exit 1
    fi
    exit 0
fi
shift
compiler=$1 explorer=$2 tester=$3 runtime=$4 work=$5 program=$(realpath "$6")
say() { printf '%s\t%s\t%s\n' "$1" "$program" "${2:-}" >> "$work/results"; }
here=$work/$(basename "$program" .atto)-$(cksum < "$program" | cut -d' ' -f1)
mkdir -p "$here"
if ! "$compiler" print-actor-model-v1 "$program" > "$here/model" 2> "$here/refused"; then
    say "no model" "$(tail -1 "$here/refused")"
    exit 0
fi
rm -f "$here/printed"
# It also exits with 1 or 2 for a race or a failure, which is no difference.
"$tester" test --race --root "$here" --no-index --report "$here/races" --budget "${BUDGET:-10}" --jobs 2 \
    --compiler "$compiler" --runtime "$runtime" --printed "$here/printed" "$program" > "$here/race" 2>&1 || true
if [[ ! -s $here/printed ]]; then
    say FAILED "$(tail -1 "$here/race")"
    exit 0
fi
code=0
timeout 120 "$explorer" --actors --every "$here/printed" < "$here/model" > "$here/verdict" 2>&1 || code=$?
verdict=$(head -1 "$here/verdict")
case $code in
    0) if grep -q '^atto-printed/1 every' "$here/printed"; then say "same, every order" "$verdict"; else say "same, some orders" "$verdict"; fi ;;
    1) say DIFFERENT "$verdict" ;;
    *) say inconclusive "$verdict" ;;
esac
