#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
rustc --version
rustc --edition=2021 --test -D warnings tests/identity_negative_census.rs -o "$work/census"
"$work/census" --nocapture
