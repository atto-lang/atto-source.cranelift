# Locked byte-returning native imports

Use a trusted regular Linux host and the matching atto-source.llvm
checkout. LLVM, SOURCE and all runtime paths must be absolute. HASH is
the operator-approved lowercase SHA-256. The compiler checks one import
and one return of a Bytes call. Never provide this driver to a tenant VM.

```sh
set -eu
export ATTO_BUFFER_CHECKER="$PWD/buffer-check"
c++ -std=c++17 -I"$LLVM/src/main/cpp" "$LLVM/native-deps/buffer-check.cpp" -o "$ATTO_BUFFER_CHECKER"
cargo build --locked --features native-buffer-v1 --bin attoc-cranelift
target/debug/attoc-cranelift --native-dep-v1 regular reverse reverse_blocking "$HASH" "$SOURCE" 'bytes->bytes' > guest.o
cc guest.o "$LLVM/native-deps/launch.c" -o guest
./guest regular reverse reverse_blocking "$HASH" "$MANAGER" "$MANIFEST" \
  "$HELPER" "$STORE" "$LOCK" "$LENGTH" < input.bin > frame.bin
```

The trusted host supplies the ABI 1.2 lock, a private working directory,
a deadline and exactly LENGTH bytes through EOF. Require exit zero, then
one little-endian unsigned 32-bit length of at most 1048576 followed by
exactly that many bytes. The shared launcher rechecks the grant and
replaces the guest process with the manager. See
atto-platform-conformance/native-buffer-v1 for both C and C++ fixtures.
