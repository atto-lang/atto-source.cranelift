#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rustc --edition=2021 --test -C overflow-checks=yes -O verification/lifetime_shared_return_exhaustive.rs -o "$work/test"
"$work/test" --nocapture | tee "$work/log"
grep -F 'shared-return cases=497664 accepted=139320 infeasible=215496 unproven=142848 coincident-mask-denials=35712' "$work/log"
grep -F 'SHARED_RETURN_FULL_WIDTH_PASS cases=259 accepted=129 unproven=64 infeasible=64 malformed=2' "$work/log"
