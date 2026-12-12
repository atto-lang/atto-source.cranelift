#!/usr/bin/env bash
# Compile the SHARED stdlib hot-deploy routing module
# (atto-common-source stdlib/core/deploy_route.atto) UNMODIFIED with this
# Cranelift backend and execute it against the shared vectors.
#
# Env: ATTO_COMMON_SOURCE = atto-common-source checkout (required)
#      ATTOC_CRANELIFT    = built attoc-cranelift / orescranelift binary
#      CC                 = C compiler for the harness (ASan/UBSan)
#      OBJCOPY            = llvm-objcopy (renames each object's entry symbol)
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
common="${ATTO_COMMON_SOURCE:?set ATTO_COMMON_SOURCE to an atto-common-source checkout}"
attoc="${ATTOC_CRANELIFT:?set ATTOC_CRANELIFT to the built compiler}"
cc="${CC:-cc}"
objcopy="${OBJCOPY:-llvm-objcopy}"
shared="$common/stdlib/core/deploy_route.atto"
vectors="$common/contracts/v1/hot-deploy/bucket-vectors-v1.txt"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
work="$(cd "$work" && pwd -P)"   # compiler denies symlinked path components

cmp "$vectors" "$root/tests/fixtures/atto-hot-deploy/bucket-vectors-v1.txt"

# Entry wrappers only; the module text is appended byte for byte.
{ cat "$shared"; printf '\npub fnc main(int sh, int sl, int kh, int kl) -> int {\n  return deploy_bucket_v1(sh, sl, kh, kl);\n}\n'; } >"$work/bucket.atto"
{ cat "$shared"; printf '\npub fnc main(int op, int a, int b, int c) -> int {\n  return op == 1 ? (deploy_routes_to_candidate(a, b) ? 1 : 0)\n    : op == 2 ? deploy_generation_next(a)\n    : op == 3 ? (deploy_bps_valid(a) ? 1 : 0)\n    : op == 4 ? (deploy_epoch_accepts(a, b) ? 1 : 0)\n    : -99;\n}\n'; } >"$work/pred.atto"

case "$(uname -s)" in Darwin) prefix=_ ;; *) prefix= ;; esac
for unit in bucket pred; do
  "$attoc" emit-object "$work/$unit.atto" >"$work/$unit.o"
  "$objcopy" --redefine-sym "${prefix}oreslang_scalar_entry=${prefix}${unit}_entry" "$work/$unit.o" "$work/$unit-entry.o"
done
"$cc" -O1 -g -fsanitize=address,undefined -fno-sanitize-recover=undefined -std=c11 \
  "$root/tests/atto_stdlib_deploy_route_cranelift.c" "$work/bucket-entry.o" "$work/pred-entry.o" \
  -o "$work/guest"
ASAN_OPTIONS=halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 "$work/guest" "$vectors" | tee "$work/out"
grep -q '^ATTO_STDLIB_DEPLOY_ROUTE_CRANELIFT_GUEST_PASS ' "$work/out"
echo "ATTO_STDLIB_DEPLOY_ROUTE_SHARED_SOURCE sha256=$(shasum -a 256 "$shared" | cut -d' ' -f1)"
