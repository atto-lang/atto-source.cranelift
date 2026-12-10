#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
rustc --edition=2021 -D warnings tests/identity_census.rs -o "$work/census"
"$work/census" > "$work/vectors"
printf '%s  %s\n' '1ef719c495e56107c7d0179c7b9cb530d566a7feca1d4ac1850cb227addf19ff' "$work/vectors" | sha256sum -c -
rustc --edition=2021 --test src/incremental_declaration_id.rs -o "$work/codec-tests"
"$work/codec-tests"
