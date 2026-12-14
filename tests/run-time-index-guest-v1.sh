#!/usr/bin/env bash
set -euo pipefail
test "$(git hash-object --no-filters tests/fixtures/time-index-guest-v1/kernels.atto)" = "7bacc0c0bfa3667dde8c073067cd9400cbb340c8"
test "$(git hash-object --no-filters tests/fixtures/time-index-guest-v1/main-suffix.atto)" = "dcd95c1032fc3fe54feb5d5e618af100411bf989"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
cat tests/fixtures/time-index-guest-v1/kernels.atto tests/fixtures/time-index-guest-v1/main-suffix.atto > "$work/guest.atto"
cargo build --locked --bin orescranelift
observed="$(timeout 30 target/debug/orescranelift run "$work/guest.atto")"
test "$observed" = 42
echo 'ATTO_TIME_INDEX_GUEST_PASS cases=32 backend=cranelift-jit'
