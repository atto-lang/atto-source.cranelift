#!/usr/bin/env bash
# Real native object generation/linking/execution; not a reference proof.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo build --locked --bin orescranelift
export ATTO_CRANELIFT="$PWD/target/debug/orescranelift"
test -x "$ATTO_CRANELIFT"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
node tests/native_closed_finite_matcher.mjs | tee "$work/match"
grep -Fx 'CRANELIFT_CLOSED_MATCHER_NATIVE_PASS probes=73 executions=6 negative=9' "$work/match"
node tests/native_scalar_switch_mask.mjs | tee "$work/switch"
grep -Fx 'CRANELIFT_SWITCH_NATIVE_PASS probes=145 executions=22 negative=8' "$work/switch"
echo CRANELIFT_NATIVE_MATCH_SWITCH_GATE_PASS
