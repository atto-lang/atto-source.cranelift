#!/usr/bin/env bash
set -euo pipefail
test "$(git hash-object tests/fixtures/philox-cursor-normal.atto)" = 9403b409bd18569fe44f6643781711e097f8aa8b
test "$(git hash-object tests/fixtures/philox-cursor-carry.atto)" = 73bec2c86f82eb636cbc53560a97e7d098052b30
test "$(git hash-object tests/fixtures/philox-cursor-terminal.atto)" = baf9c9c824afd52496316d9b3366ef4ec2ea3eb1
cargo build --locked --bin orescranelift
for scenario in normal carry terminal; do
  test "$(timeout 30s target/debug/orescranelift run "tests/fixtures/philox-cursor-$scenario.atto")" = 42
  echo "PHILOX_SCALAR_CURSOR_PASS scenario=$scenario"
done
git diff --exit-code HEAD --
echo PHILOX_SCALAR_CURSOR_ALL_PASS words=23 sequences=3
