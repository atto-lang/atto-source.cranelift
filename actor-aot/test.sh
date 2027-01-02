#!/bin/sh
set -eu
export ATTO_WORKERS_MAX_CHILDREN=2
cd "$(dirname "$0")"
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
rustc --edition 2024 -D warnings --test lower.rs -o "$tmp/tests"
"$tmp/tests"
rustc --edition 2024 -D warnings lower.rs -o "$tmp/lower"
if [ "${USE_LLVM17:-0}" = 1 ]; then
    test -z "${ATTO_COMPILER:-}"
    cc -std=c11 -Wall -Wextra -Werror llvm_emit.c -lLLVM-17 -o "$tmp/llvm_emit"
fi
run_actor(){
    name=$1
    expected=$2
    mode=$3
    dir="$tmp/$name"
    if [ -n "${ATTO_COMPILER:-}" ]; then
        "$ATTO_COMPILER" emit-actor-bundle-v1 "$4" "$dir"
        test -s "$dir/receive.o"
        test -s "$dir/entry.rs"
    else
        "$tmp/lower" "$4" "$dir"
    fi
    set --
    if [ "${USE_LLVM17:-0}" = 1 ]; then
        "$tmp/llvm_emit" "$dir/receive.ll" "$dir/receive.o"
        set -- --cfg native_object -C "link-arg=$dir/receive.o"
    fi
    if [ -n "${ATTO_COMPILER:-}" ]; then
        set -- --cfg checked_native_object -C "link-arg=$dir/receive.o"
    fi
    ATTO_ENTRY="$dir/entry.rs" rustc -D warnings --edition 2024 -O lifecycle.rs "$@" -o "$dir/actor"
    if [ "$name" != changed ]; then
        ATTO_ENTRY="$dir/entry.rs" rustc -D warnings --edition 2024 --test lifecycle.rs "$@" -o "$dir/cancel"
        timeout 90 "$dir/cancel" > "$dir/results" || { cat "$dir/results"; exit 1; }
        grep -Fx "test suspended_cancel_fences_wake_and_preserves_other_child ... ok" "$dir/results"
        grep -Fx "test direct_mail_survives_tenant_revocation ... ok" "$dir/results"
        grep -Fx "test copied_reply_outlives_retired_sender ... ok" "$dir/results"
        grep "test result: ok" "$dir/results"
    fi
    "$dir/actor" > "$dir/out" 2> "$dir/trace"
    printf '%s' "$expected" | cmp - "$dir/out"
    if [ "$name" = counter ]; then
        printf 'ready Serial\nsent\noutput\nsent\noutput\ndone\n' | cmp - "$dir/trace"
    elif [ "$name" = independent ]; then
        printf 'ready Concurrent\nready Serial\nsent\nsent\noutput\noutput\ndone\ndone\n' | cmp - "$dir/trace"
    elif [ "$name" = mixed ]; then
        printf 'ready Concurrent\nready Serial\nsent\nsent\noutput\ndone\ndone\n' | cmp - "$dir/trace"
    elif [ "$name" = siblings ]; then
        printf 'ready %s\nready %s\nsent\nsent\noutput\ndone\ndone\n' "$mode" "$mode" | cmp - "$dir/trace"
    else
        printf 'ready %s\nsent\noutput\ndone\n' "$mode" | cmp - "$dir/trace"
    fi
    echo "$name $mode output=$expected"
}
run_actor counter 742 Serial counter.atto
run_actor ordinary 42 Concurrent ordinary.atto
run_actor serial 42 Serial serial.atto
run_actor siblings 42 Concurrent siblings.atto
run_actor mixed 42 Mixed mixed.atto
run_actor independent 3118 Independent independent.atto
sed 's/A1/Counter/g;s/41/70/;s/+ 1/+ 13/' ordinary.atto > "$tmp/changed.atto"
run_actor changed 83 Concurrent "$tmp/changed.atto"

if [ -n "${ATTO_COMPILER:-}" ]; then
    sed 's/ under workers//' ordinary.atto > "$tmp/orphan.atto"
    if "$ATTO_COMPILER" emit-actor-bundle-v1 "$tmp/orphan.atto" "$tmp/rejected" 2>"$tmp/error"; then exit 1; fi
    grep -F E_SUPERVISOR_REQUIRED "$tmp/error"
    test ! -e "$tmp/rejected"
    mkdir "$tmp/existing"
    if "$ATTO_COMPILER" emit-actor-bundle-v1 ordinary.atto "$tmp/existing"; then exit 1; fi
    test ! -e "$tmp/existing/receive.o"
fi

# Reuse linked guests. A refused group must emit nothing before the diagnostic.
ATTO_WORKERS_MAX_CHILDREN=1
for name in ordinary serial; do
    "$tmp/$name/actor" > "$tmp/out" 2> "$tmp/events"
    printf 42 | cmp - "$tmp/out"
    grep -Fx done "$tmp/events"
done
denied() {
    status=0
    "$tmp/siblings/actor" > "$tmp/out" 2> "$tmp/events" || status=$?
    test "$status" = 1
    test ! -s "$tmp/out"
    printf '%s\n' "$1" | cmp - "$tmp/events"
}
denied E_SPAWN_QUOTA
for ATTO_WORKERS_MAX_CHILDREN in '' 0 9 01 '1 ' +1 bad; do
    denied E_SPAWN_POLICY
done
echo 'PASS supervised worker budget'

if [ -c /dev/full ]; then
    status=0
    ATTO_WORKERS_MAX_CHILDREN=1 "$tmp/counter/actor" >/dev/full 2>"$tmp/events" || status=$?
    test "$status" = 1
    grep -Fx sent "$tmp/events"
    if grep -Ex 'output|done' "$tmp/events"; then exit 1; fi
fi
