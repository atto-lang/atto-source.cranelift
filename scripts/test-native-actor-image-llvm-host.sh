#!/usr/bin/env bash
# Native actor images from two compilers in one live LLVM actor runtime.
#
# Builds the same Counter versions with this compiler and with atto-source.llvm,
# then runs LLVM's own hot-deploy and migration test hosts, unmodified, for every
# pairing of running image and upgrade: canary, promote, supervisor restart,
# rollback, derived migrations and written `upgrade from` / `downgrade to`
# blocks, under ASan and UBSan.
#
# Env:
#   ATTO_LLVM_ROOT   atto-source.llvm checkout (runtime and test host)
#   ATTOLANG_LLVMC   its built oreslang-llvmc
#   ATTOC_CRANELIFT  this repository's built orescranelift
#   CLANG            clang matching the LLVM of ATTOLANG_LLVMC
#   CC               sanitizing C compiler (default: clang; on macOS the system one)
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
llvm="${ATTO_LLVM_ROOT:?set ATTO_LLVM_ROOT to an atto-source.llvm checkout}"
llvmc="${ATTOLANG_LLVMC:?set ATTOLANG_LLVMC to its built oreslang-llvmc}"
cranelift="${ATTOC_CRANELIFT:-$root/target/debug/orescranelift}"
clang="${CLANG:-clang}"
rt="$llvm/src/main/cpp/oreslang/runtime"
work="$(cd "$(mktemp -d)" && pwd -P)"; trap 'rm -rf "$work"' EXIT
fail() { echo "NATIVE_ACTOR_IMAGE_FAIL: $*" >&2; exit 1; }

case "$(uname -s)" in
  Darwin) cc="${CC:-/usr/bin/clang}"
          so_flags=(-shared -undefined dynamic_lookup); host_flags=() ;;
  *)      cc="${CC:-clang}"
          so_flags=(-shared -Wl,-Bsymbolic -Wl,--unresolved-symbols=ignore-all)
          host_flags=(-rdynamic -ldl) ;;
esac
san=(-fsanitize=address,undefined -fno-omit-frame-pointer -fno-sanitize-recover=undefined)
runtime=(AttoActorDeployV1 ActorOwnedI64Heap NativeActorScheduler NativeOresVM NativeActorFuture
         SourceActorBootstrap NativeExecutionContextStore NativeContinuationStore
         NativeAwaitTraceBridge NativeLogicalTrace NativeActorLogicalFramesV1)
deploy=(counter-v1 counter-v2 counter-v3-unhealthy counter-v4-schema counter-v5-renamed)
migrate=(v1 v2 v3-one-way v4-may-fail v5-on-start)

# Wait for the given background jobs; fail if any of them did.
settle() { local pid; for pid in "$@"; do wait "$pid" || fail "a parallel step failed"; done; }

mkdir "$work/src" "$work/llvm" "$work/cranelift" "$work/rt"
for v in "${deploy[@]}"; do cp "$root/tests/fixtures/native-actor-image/$v.atto" "$work/src/"; done
# Comments are outside the Cranelift actor profile.
for v in "${migrate[@]}"; do
  grep -v '^//' "$llvm/tests/fixtures/atto-actor-migration/$v.atto" >"$work/src/$v.atto"
done
build() { # name
  "$llvmc" --target=host "--actor-state-manifest=$work/llvm/$1.manifest" "$work/src/$1.atto" >"$work/$1.ll"
  "$clang" -O2 -fPIC -Wno-override-module -c -x ir "$work/$1.ll" -o "$work/llvm/$1.o"
  "$cranelift" emit-native-actor-image-v1 "$work/src/$1.atto" \
    "$work/cranelift/$1.o" "$work/cranelift/$1.manifest"
  cmp "$work/llvm/$1.manifest" "$work/cranelift/$1.manifest"
  "$llvmc" --target=host "--actor-abi=$work/llvm/$1.attoabi" "--actor-interface=$work/llvm/$1.attoi" \
    "$work/src/$1.atto" >/dev/null
  "$cranelift" emit-native-actor-interface-v1 "$work/src/$1.atto" \
    "$work/cranelift/$1.attoabi" "$work/cranelift/$1.attoi"
  cmp "$work/llvm/$1.attoabi" "$work/cranelift/$1.attoabi"
  cmp "$work/llvm/$1.attoi" "$work/cranelift/$1.attoi"
  local compiler
  for compiler in llvm cranelift; do
    "$cc" "${so_flags[@]}" "$work/$compiler/$1.o" -o "$work/$compiler/$1.module"
  done
}
# Only LLVM accepts a computed initializer, which every host must refuse to migrate.
computed() {
  "$llvmc" --target=host "$llvm/tests/fixtures/atto-hot-deploy-receive/counter-v7-nonconstant.atto" >"$work/v7.ll"
  "$clang" -O2 -fPIC -Wno-override-module -c -x ir "$work/v7.ll" -o "$work/v7.o"
  "$cc" "${so_flags[@]}" "$work/v7.o" -o "$work/v7.module"
}
compile() { # source object
  "$cc" -O1 -g "${san[@]}" -std=c11 -pthread -DORESLANG_SOURCE_ACTOR_TESTING \
    -I "$llvm/src/main/cpp" -c "$1" -o "$2"
}
pids=()
for v in "${deploy[@]}" "${migrate[@]}"; do build "$v" & pids+=("$!"); done
computed & pids+=("$!")
for f in "${runtime[@]}"; do compile "$rt/$f.c" "$work/rt/$f.o" & pids+=("$!"); done
compile "$llvm/tests/atto_actor_hot_deploy_v1_test.c" "$work/deploy-host.o" & pids+=("$!")
compile "$llvm/tests/atto_actor_migration_v1_test.c" "$work/migrate-host.o" & pids+=("$!")
settle "${pids[@]}"

# Same source, same exported identity: compare descriptor, fields, traits and migrations.
cat >"$work/words.c" <<'C'
#include <dlfcn.h>
#include <inttypes.h>
#include <stdio.h>
/* Stand-ins for the runtime an image imports. Nothing here runs image code. */
#define STUB(name) void name(void) {}
STUB(ores_actor_i64_heap_field_try_init) STUB(ores_actor_i64_heap_field_try_read)
STUB(ores_actor_i64_heap_field_try_write) STUB(oreslang_source_actor_frame_push)
STUB(oreslang_source_actor_frame_store_i64) STUB(oreslang_source_actor_frame_load_i64)
STUB(oreslang_source_actor_frame_pop) STUB(oreslang_source_actor_panic)
struct block { uint64_t reverse, count; const uint64_t* fields; int (*run)(void); };
struct blocks { uint64_t count; const struct block* entries; };
int main(int argc, char** argv) {
    void* image = argc == 2 ? dlopen(argv[1], RTLD_LAZY | RTLD_LOCAL) : NULL;
    const uint64_t* abi = image ? dlsym(image, "atto_actor_Counter_abi_v1") : NULL;
    const uint64_t* fields = image ? dlsym(image, "atto_actor_Counter_fields_v1") : NULL;
    const uint64_t* traits = image ? dlsym(image, "atto_actor_Counter_traits_v1") : NULL;
    if (!abi || !fields || !traits) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    const struct blocks* m = dlsym(image, "atto_actor_Counter_migrations_v1");
    for (int i = 0; i < 8; ++i) printf("abi %d %" PRIx64 "\n", i, abi[i]);
    for (uint64_t i = 0; i <= fields[0] * 5; ++i) printf("field %" PRIu64 " %" PRIx64 "\n", i, fields[i]);
    for (uint64_t i = 0; i < traits[0] / 8; ++i) printf("trait %" PRIu64 " %" PRIx64 "\n", i, traits[i]);
    for (uint64_t b = 0; m && b < m->count; ++b) {
        printf("block %" PRIu64 " reverse %" PRIu64 "\n", b, m->entries[b].reverse);
        for (uint64_t i = 0; i < m->entries[b].count * 2; ++i) printf("  %" PRIx64 "\n", m->entries[b].fields[i]);
        if (!m->entries[b].run) return 1;
    }
    return 0;
}
C
"$cc" "$work/words.c" ${host_flags[@]+"${host_flags[@]}"} -o "$work/words"
for v in "${deploy[@]}" "${migrate[@]}"; do
  "$work/words" "$work/llvm/$v.module" >"$work/$v.llvm.words"
  "$work/words" "$work/cranelift/$v.module" >"$work/$v.cranelift.words"
  diff "$work/$v.llvm.words" "$work/$v.cranelift.words" || fail "$v: exported words differ"
done
grep -q '^block 1 reverse 1' "$work/v2.cranelift.words" || fail "v2 exports no downgrade block"
echo "NATIVE_ACTOR_IMAGE_IDENTITY_PASS versions=$((${#deploy[@]} + ${#migrate[@]})) manifests=identical"

# LLVM's compile-time upgrade check reads a Cranelift manifest as the old version.
check() { "$llvmc" --target=host "--upgrade-from=$work/cranelift/$1.manifest" "$work/src/$2.atto" >/dev/null 2>"$work/err"; }
check v1 v2 || fail "LLVM refused v1 -> v2 from a Cranelift manifest"
if check counter-v1 counter-v5-renamed; then fail "LLVM accepted a rename"; fi
grep -q E_UPGRADE_MIGRATE_MISSING "$work/err" || fail "wrong diagnostic for a rename"

export ASAN_OPTIONS=halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1
modules() { local dir="$1" v; shift; for v in "$@"; do printf '%s\n' "$dir/$v.module"; done; }
# Since rollouts by customer, LLVM's host also reads the key vectors.
vectors=("$llvm/tests/fixtures/atto-hot-deploy/bucket-vectors-v1.txt")
keys="$llvm/tests/fixtures/atto-hot-deploy/key-vectors-v1.txt"
if [ -f "$keys" ]; then vectors+=("$keys"); fi
# Link one host with its running image, then try both compilers' upgrades.
pair() { # running upgrade
  local at="$work/$1-$2" marker images=()
  while read -r m; do images+=("$m"); done < <(modules "$work/$2" "${deploy[@]:1}")
  "$cc" "${san[@]}" -pthread "$work/$1/counter-v1.o" "$work/deploy-host.o" "$work"/rt/*.o \
    ${host_flags[@]+"${host_flags[@]}"} -o "$at.deploy"
  "$at.deploy" "${images[@]}" "$work/v7.module" "${vectors[@]}" \
    >"$at.out" 2>&1 \
    || { tail -40 "$at.out" >&2; fail "deploy running=$1 upgrade=$2"; }
  for marker in SCHEMA_GATE CANARY CANARY_PANIC PROMOTE SUPERVISOR_RESTART ROLLBACK \
                SCHEMA_MIGRATION MIGRATION_FAILURE MIGRATION_BUDGET; do
    grep -q "^ATTO_DEPLOY_${marker}_PASS " "$at.out" || fail "deploy $1 $2: no $marker"
  done
  grep -q '^ATTO_ACTOR_HOT_DEPLOY_V1_PASS ' "$at.out" || fail "deploy $1 $2: incomplete"

  images=()
  while read -r m; do images+=("$m"); done < <(modules "$work/$2" "${migrate[@]:1}")
  "$cc" "${san[@]}" -pthread "$work/$1/v1.o" "$work/migrate-host.o" "$work"/rt/*.o \
    ${host_flags[@]+"${host_flags[@]}"} -o "$at.migrate"
  "$at.migrate" "${images[@]}" >"$at.out" 2>&1 \
    || { tail -40 "$at.out" >&2; fail "migrate running=$1 upgrade=$2"; }
  grep -qx ATTO_ACTOR_MIGRATION_V1_PASS "$at.out" || fail "migrate $1 $2: incomplete"
  echo "NATIVE_ACTOR_IMAGE_HOT_SWAP_PASS running=$1 upgrade=$2 hosts=deploy,migration"
}
pids=()
for running in llvm cranelift; do
  for upgrade in llvm cranelift; do pair "$running" "$upgrade" & pids+=("$!"); done
done
settle "${pids[@]}"
echo NATIVE_ACTOR_IMAGE_LLVM_HOST_V1_PASS
