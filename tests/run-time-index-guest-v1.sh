#!/usr/bin/env bash
set -euo pipefail
test "$(git hash-object --no-filters tests/fixtures/time-index-guest-v1/kernels.atto)" = "6bd600838bff940ea5dd56edfeba5103ab47e637"
test "$(git hash-object --no-filters tests/fixtures/time-index-guest-v1/main-suffix.atto)" = "284f60205de56dcb7637caf8befdc3641ce513fd"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
cat tests/fixtures/time-index-guest-v1/kernels.atto tests/fixtures/time-index-guest-v1/main-suffix.atto > "$work/guest.atto"
cargo build --locked --bin orescranelift
observed="$(timeout 30 target/debug/orescranelift run "$work/guest.atto")"
test "$observed" = 42
echo 'ATTO_TIME_INDEX_GUEST_PASS cases=32 backend=cranelift-jit'
