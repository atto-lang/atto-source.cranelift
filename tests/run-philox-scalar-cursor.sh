#!/usr/bin/env bash
set -euo pipefail
test "$(git hash-object tests/fixtures/philox-cursor-normal.atto)" = 9bf50a2d7f3c00c40798e2e6a31a0f6ae8511030
test "$(git hash-object tests/fixtures/philox-cursor-carry.atto)" = 74af538bdd9d2342464ccabeaa3fead344d7c9ff
test "$(git hash-object tests/fixtures/philox-cursor-terminal.atto)" = baf9c9c824afd52496316d9b3366ef4ec2ea3eb1
cargo build --locked --bin orescranelift
for scenario in normal carry terminal; do
  test "$(timeout 30s target/debug/orescranelift run "tests/fixtures/philox-cursor-$scenario.atto")" = 42
  echo "PHILOX_SCALAR_CURSOR_PASS scenario=$scenario"
done
git diff --exit-code HEAD --
echo PHILOX_SCALAR_CURSOR_ALL_PASS words=23 sequences=3
