#!/bin/sh
# Single-source adapter for the shared supervised lifecycle checks.
set -eu
test "$#" -eq 1
case "$1" in /*) source_path=$1 ;; *) source_path=$PWD/$1 ;; esac
cd "$(dirname "$0")"
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
dir="$tmp/bundle"
case "${ACTOR_BACKEND:?select rust, llvm17 or cranelift}" in
    rust|llvm17)
        rustc --edition 2024 -D warnings lower.rs -o "$tmp/lower"
        "$tmp/lower" "$source_path" "$dir"
        if [ "$ACTOR_BACKEND" = llvm17 ]; then
            cc -std=c11 -Wall -Wextra -Werror llvm_emit.c -lLLVM-17 -o "$tmp/llvm_emit"
            "$tmp/llvm_emit" "$dir/receive.ll" "$dir/receive.o"
        fi ;;
    cranelift)
        "${ATTO_COMPILER:?set absolute compiler path}" emit-actor-bundle-v1 "$source_path" "$dir" ;;
    *) exit 2 ;;
esac
set --
if [ "$ACTOR_BACKEND" != rust ]; then
    test -s "$dir/receive.o"
    if [ "$ACTOR_BACKEND" = cranelift ]; then
        set -- --cfg checked_native_object -C "link-arg=$dir/receive.o"
    else
        set -- --cfg native_object -C "link-arg=$dir/receive.o"
    fi
fi
ATTO_ENTRY="$dir/entry.rs" rustc -D warnings --edition 2024 lifecycle.rs "$@" -o "$dir/actor"
"$dir/actor"
