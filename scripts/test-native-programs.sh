#!/usr/bin/env bash
# Compiles, links and runs whole programs, each described by its first lines.
#
# usage: ATTO_LLVM_ROOT=DIR scripts/test-native-programs.sh COMPILER OUTPUT SUITE[/NAME]...
#
# SUITE is a folder of tests/fixtures. Its pass/ programs start with any of
#   // flags: --carriers 1     options of the program; several lines are several runs
#   // exit: 1                 the exit status, 42 without this line
#   // order: a | b | c        these lines are printed, in this order
#   // says: text              some line contains this
#   // never: text             no line contains this
#   // threads: own:Busy=2     while it runs, so many of its threads have this
#                              name (on Linux, where others can see the names)
#   // env: NAME=value        a variable in its environment, where \xff is a byte; several
#                              lines are several
#   // before: command         runs in a new empty folder, in which the program then starts
#   // after: command          has to succeed there when the program has ended
#   // stop: text              it gets SIGTERM once it has printed this line
#   // scheduled: yes          it also runs in chosen orders, like in atto test --race:
#                              the same order twice gives the same record
# and its reject/ programs start with the error that the compiler must give:
#   // expect: text
#
#   ATTO_LLVM_ROOT   atto-source.llvm checkout, which holds the runtime
#   SANITIZE         1 for the address and undefined-behaviour sanitizers,
#                    thread for the thread sanitizer
#   ATTO_TEST_JOBS   programs at once, 4 by default
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
llvm="${ATTO_LLVM_ROOT:?set ATTO_LLVM_ROOT to an atto-source.llvm checkout}"
if [[ $# -lt 3 ]]; then printf 'usage: %s COMPILER OUTPUT SUITE[/NAME]...\n' "$0" >&2; exit 2; fi
compiler="$1"
mkdir -p "$2"
output="$(cd "$2" && pwd -P)"
shift 2
rm -rf "$output/runtime" "$output/results"
mkdir -p "$output/results"
export ATTO_RUNTIME_OBJECTS="$output/runtime"
export UBSAN_OPTIONS="halt_on_error=1:print_stacktrace=1${UBSAN_OPTIONS:+:$UBSAN_OPTIONS}"
export TSAN_OPTIONS="halt_on_error=1${TSAN_OPTIONS:+:$TSAN_OPTIONS}"

fail() { # fail NAME REASON [LOG]
    printf 'FAIL %s: %s\n' "$1" "$2"
    if [[ $# -gt 2 && -f "$3" ]]; then tail -n 40 "$3"; fi
    : > "$output/results/${1//\//-}.failed"
}
said() { sed -n "s#^// $1: ##p" "$2"; } # said WORD FILE: what the program's lines say
alive() { kill -0 "$1" 2>/dev/null; }

in_order() { # in_order LOG 'a | b | c'
    awk -v want="$2" 'BEGIN { n = split(want, line, / \| /); at = 1 }
        at <= n && $0 == line[at] { at++ }
        END { if (at <= n) { print line[at]; exit 1 } }' "$1"
}

run_once() { # run_once NAME FILE BINARY RUN FLAGS
    local name="$1" file="$2" log="$3/run-$4.log" flags="$5" status=0 pid end want seen count text
    local folder="$3/folder-$4"
    rm -rf "$folder"
    mkdir -p "$folder"
    if ! (cd "$folder" && bash -euo pipefail -c "$(said before "$file")") > "$log" 2>&1; then
        fail "$name" 'its folder could not be made' "$log"
        return
    fi
    local variables=()
    while IFS= read -r want; do
        if [[ -n "$want" ]]; then variables+=("$(printf '%b' "$want")"); fi
    done <<< "$(said env "$file")"
    # shellcheck disable=SC2086
    (cd "$folder" && exec env ${variables[@]+"${variables[@]}"} "$3/native-cli" $flags) > "$log" 2>&1 &
    pid=$!
    end=$((SECONDS + 120))
    want="$(said threads "$file")"
    if [[ -n "$want" && -d "/proc/$pid/task" ]]; then
        seen=
        while alive "$pid" && ((SECONDS < end)); do
            count="$(cat "/proc/$pid/task/"*/comm 2>/dev/null | grep -cxF "${want%=*}" || true)"
            if [[ "$count" == "${want##*=}" ]]; then seen=yes; break; fi
            sleep 0.01
        done
        if [[ -z "$seen" ]]; then fail "$name" "never had the threads $want, last $count" "$log"; fi
    fi
    text="$(said stop "$file")"
    if [[ -n "$text" ]]; then
        until grep -qxF "$text" "$log" || ! alive "$pid" || ((SECONDS >= end)); do sleep 0.02; done
        sleep 0.1
        kill -TERM "$pid" 2>/dev/null || true
    fi
    while alive "$pid"; do
        if ((SECONDS >= end)); then
            kill -KILL "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
            fail "$name" "still running after 120 seconds ($flags)" "$log"
            return
        fi
        sleep 0.05
    done
    wait "$pid" || status=$?
    want="$(said exit "$file")"
    if ((status != ${want:-42})); then
        fail "$name" "exit $status, expected ${want:-42} ($flags)" "$log"
        return
    fi
    while IFS= read -r want; do
        if [[ -n "$want" ]] && ! text="$(in_order "$log" "$want")"; then
            fail "$name" "no line '$text' in its place ($flags)" "$log"
            return
        fi
    done <<< "$(said order "$file")"
    while IFS= read -r want; do
        if [[ -n "$want" ]] && ! grep -qF "$want" "$log"; then
            fail "$name" "it did not print '$want' ($flags)" "$log"
            return
        fi
    done <<< "$(said says "$file")"
    while IFS= read -r want; do
        if [[ -n "$want" ]] && grep -qF "$want" "$log"; then
            fail "$name" "it printed '$want' ($flags)" "$log"
            return
        fi
    done <<< "$(said never "$file")"
    if ! (cd "$folder" && bash -euo pipefail -c "$(said after "$file")") >> "$log" 2>&1; then
        fail "$name" "its folder is not as expected afterwards ($flags)" "$log"
    fi
}

# The orders that `atto test --race` tries. There every actor is on one carrier.
run_scheduled() { # run_scheduled NAME DIR
    local name="$1" at="$2/scheduled" seed turn status pid end
    ATTO_SCHEDULE_CONTROL=1 bash "$llvm/scripts/build-native-source-cli.sh" "$2.o" "$at" > "$2/scheduled.log" 2>&1 ||
        { fail "$name" 'it did not link for chosen orders' "$2/scheduled.log"; return 0; }
    for seed in 1 2 3; do
        printf 'random %s\n' "$seed" > "$at/plan-$seed"
        for turn in 1 2; do
            status=0
            rm -f "$at/trace-$seed-$turn"
            "$at/native-cli" --threads 8 --schedule-plan "$at/plan-$seed" --schedule-trace "$at/trace-$seed-$turn" > "$at/run.log" 2>&1 &
            pid=$!
            end=$((SECONDS + 120))
            while alive "$pid" && ((SECONDS < end)); do sleep 0.05; done
            kill -KILL "$pid" 2>/dev/null || true
            wait "$pid" || status=$?
            if ((status != 42)); then fail "$name" "order $seed: exit $status, expected 42" "$at/run.log"; return 0; fi
        done
        if ! cmp -s "$at/trace-$seed-1" "$at/trace-$seed-2"; then fail "$name" "order $seed gave two different records"; return 0; fi
    done
}

one() { # one SUITE KIND NAME
    local name="$1/$3" file="$root/tests/fixtures/$1/$2/$3.atto" at="$output/$1/$3" expected flags run=0
    mkdir -p "$at"
    if [[ "$2" == reject ]]; then
        expected="$(said expect "$file")"
        if "$compiler" emit-hosted-nominal-object-v1 "$file" > "$at.o" 2> "$at.log"; then
            fail "$name" 'the compiler accepted it'
        elif [[ -z "$expected" ]] || ! grep -qF "$expected" "$at.log"; then
            fail "$name" "it was refused without: $expected" "$at.log"
        else
            printf 'ok   %s\n' "$name"
        fi
        return
    fi
    "$compiler" emit-hosted-nominal-object-v1 "$file" > "$at.o" 2> "$at.log" ||
        { fail "$name" 'the compiler refused it' "$at.log"; return 0; }
    bash "$llvm/scripts/build-native-source-cli.sh" "$at.o" "$at" > "$at.log" 2>&1 ||
        { fail "$name" 'it did not link' "$at.log"; return 0; }
    while IFS= read -r flags; do
        run=$((run + 1))
        run_once "$name" "$file" "$at" "$run" "$flags"
    done <<< "$(said flags "$file")"
    if [[ -n "$(said scheduled "$file")" ]]; then run_scheduled "$name" "$at"; fi
    if [[ ! -e "$output/results/${name//\//-}.failed" ]]; then printf 'ok   %s (%s runs)\n' "$name" "$run"; fi
}

programs=()
for wanted in "$@"; do
    suite="${wanted%%/*}"
    only=
    if [[ "$wanted" == */* ]]; then only="${wanted#*/}"; fi
    for kind in pass reject; do
        for file in "$root/tests/fixtures/$suite/$kind"/*.atto; do
            [[ -e "$file" ]] || continue
            name="$(basename "$file" .atto)"
            if [[ -z "$only" || "$only" == "$name" ]]; then programs+=("$suite $kind $name"); fi
        done
    done
done
if [[ ${#programs[@]} == 0 ]]; then printf 'no such program: %s\n' "$*" >&2; exit 2; fi
# The first program compiles the runtime for the others.
one ${programs[0]}
for program in "${programs[@]:1}"; do
    while (($(jobs -rp | wc -l) >= ${ATTO_TEST_JOBS:-4})); do sleep 0.1; done
    one $program &
done
wait
failed="$(find "$output/results" -name '*.failed' | wc -l | tr -d ' ')"
printf '%s programs, %s failed\n' "${#programs[@]}" "$failed"
[[ "$failed" == 0 ]]
