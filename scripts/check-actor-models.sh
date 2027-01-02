#!/usr/bin/env bash
# Compares compiled actor programs with their models (docs/ACTOR_MODEL_V1.md).
# Each program is compiled to native code and run several times. Every text that
# it prints must be one that the model allows.
#
#   scripts/check-actor-models.sh COMPILER EXPLORER NATIVE_BUILDER WORK PROGRAM.atto...
#
# COMPILER        orescranelift
# EXPLORER        atto-model-checker, from atto-lang/atto-model-checker.rs
# NATIVE_BUILDER  scripts/build-native-source-cli.sh in atto-lang/atto-source.llvm
# WORK            a directory for what is built; a second run uses it again
#
# RUNS (5) is how often each program runs with each of CARRIERS ("1 2 4 10").
# JOBS (3) programs are checked at a time. Exit 1: a program printed something
# that its model does not allow.
set -euo pipefail
if (($# < 5)); then
    sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2
    exit 2
fi
if [[ "$1" != --one ]]; then
    compiler=$(realpath "$1") explorer=$(realpath "$2") builder=$(realpath "$3")
    mkdir -p "$4"
    work=$(realpath "$4")
    shift 4
    : > "$work/results"
    # The first build also compiles the runtime that the others use.
    printf '%s\0' "$1" | xargs -0 -n 1 bash "$0" --one "$compiler" "$explorer" "$builder" "$work"
    shift
    if (($#)); then
        printf '%s\0' "$@" | xargs -0 -n 1 -P "${JOBS:-3}" bash "$0" --one "$compiler" "$explorer" "$builder" "$work"
    fi
    sort "$work/results" | cut -f1 | uniq -c
    if grep -E '^(NOT POSSIBLE|FAILED)' "$work/results"; then exit 1; fi
    exit 0
fi
shift
compiler=$1 explorer=$2 builder=$3 work=$4 program=$5
say() { printf '%s\t%s\n' "$1" "$program" >> "$work/results"; }
name=$(basename "$program" .atto)-$(cksum < "$program" | cut -d' ' -f1)
here=$work/$name
mkdir -p "$here"
if ! "$compiler" print-actor-model-v1 "$program" > "$here/model" 2> "$here/refused"; then
    say "no model"
    exit 0
fi
if ! timeout 60 "$explorer" --actors < "$here/model" > "$here/outputs" 2>&1; then
    say "model not explored to the end"
    exit 0
fi
if grep -q 'waits forever' "$here/outputs"; then
    say "can wait forever, not run"
    exit 0
fi
if [[ ! -x $here/native-cli ]]; then
    "$compiler" emit-hosted-nominal-object-v1 "$program" > "$here/program.o"
    if ! ATTO_RUNTIME_OBJECTS=$work/runtime bash "$builder" "$here/program.o" "$here" > "$here/build" 2>&1 &&
        [[ ! -x $here/native-cli ]]; then
        say "not linked"
        exit 0
    fi
fi
# The distinct outputs of all runs, each checked once.
rm -f "$here"/printed-*
for carriers in ${CARRIERS:-1 2 4 10}; do
    for ((run = 0; run < ${RUNS:-5}; ++run)); do
        code=0
        timeout 60 "$here/native-cli" --carriers "$carriers" -- > "$here/now" 2> "$here/errors" < /dev/null || code=$?
        if ((code >= 124)); then
            say "FAILED with $code on $carriers carriers"
            exit 0
        fi
        mv "$here/now" "$here/printed-$(cksum < "$here/now" | cut -d' ' -f1)"
    done
done
for printed in "$here"/printed-*; do
    if ! "$explorer" --actors --printed "$printed" < "$here/model" > "$here/verdict" 2>&1; then
        say "NOT POSSIBLE: $(tail -1 "$here/verdict")"
        exit 0
    fi
done
say "agrees"
