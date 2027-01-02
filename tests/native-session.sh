#!/bin/sh
# Build with ATTO_LLVM_ROOT=/trusted/llvm cargo build --locked --features native-session-v1
set -eu
driver=${ATTO_CRANELIFT_DRIVER:-target/debug/attoc-cranelift}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
hash=$(printf '%064d' 0)
src=$tmp/test.atto
cat > "$src" <<'ATTO'
import store from "native:archive_store";
pub fnc main(Bytes payload): int {
  const db = store.open_blocking();
  defer db.close();
  const stmt = db.prepare_verify_blocking();
  defer stmt.close();
  const int row = db.append_blocking(payload);
  return stmt.verify_blocking(row, payload);
}
ATTO
emit() { "$driver" --native-session-v1 "$1" archive_store session_blocking "$hash" "$src"; }
reject() {
    status=0
    emit "$1" > "$tmp/rejected" 2>/dev/null || status=$?
    test "$status" = 1
    test ! -s "$tmp/rejected"
}
emit regular > "$tmp/main.o"
cat > "$tmp/verify.c" <<'C'
#include <string.h>
int atto_native_launch_session(int argc, char **argv, const char *pkg, const char *symbol,
                               const char *digest, const char *plan) {
    return !(argc == 2 && !strcmp(argv[1],"probe") && !strcmp(pkg,"archive_store") &&
             !strcmp(symbol,"session_blocking") && strlen(digest)==64 &&
             strspn(digest,"0")==64 && !strcmp(plan,"p00a00s01r02"));
}
C
"${CC:-cc}" -std=c17 -Wall -Wextra -Werror "$tmp/main.o" "$tmp/verify.c" -o "$tmp/check"
"$tmp/check" probe
reject tenant
if "$driver" --native-session-v1 tenant archive_store session_blocking "$hash" "$src" -o "$tmp/out" > "$tmp/denied" 2>/dev/null; then exit 1; fi
test ! -e "$tmp/out"
test ! -s "$tmp/denied"
mv "$src" "$tmp/good"
ln -s "$tmp/good" "$src"
reject regular
rm "$src"
mkfifo "$src"
reject regular
rm "$src"
sed 's/defer stmt.close()/stmt.close()/' "$tmp/good" > "$src"
reject regular
truncate -s 262145 "$src"
reject regular

# Optional integration with a trusted host and a real native dependency.
if [ "$#" = 0 ]; then exit 0; fi
test "$#" = 3
llvm=$1 abi=$2 manager=$3
image=$abi/build/archive_store.so
helper=$abi/build/pinned
hash=$(sha256sum "$image" | cut -d' ' -f1)
cp "$tmp/good" "$src"
emit regular > "$tmp/main.o"
"${CC:-cc}" -std=c17 -Wall -Wextra -Werror "$tmp/main.o" "$llvm/native-deps/launch.c" -o "$tmp/main"
manifest=$tmp/.atto.pkg.toml
cat > "$manifest" <<TOML
schema_version="1"
[project]
root="."
name="test"
version="1"
[entrypoints]
main="test.atto"
[native]
archive_store="$hash"
TOML
mkdir -m 700 "$tmp/store" "$tmp/db"
"$manager" "$manifest" --profile regular --allow-native archive_store "$hash" --host "$helper" "$tmp/store" install "$image"
cd "$tmp/db"
run() {
    "$tmp/main" "$1" archive_store session_blocking "$hash" "$manager" "$manifest" "$helper" "$tmp/store" 3
}
printf '\000\377\200' > "$tmp/data"
if run tenant < "$tmp/data" > "$tmp/denied"; then exit 1; fi
test ! -s "$tmp/denied"
saved_hash=$hash
hash=$(printf '%064d' 0)
if run regular < "$tmp/data" > "$tmp/denied"; then exit 1; fi
test ! -s "$tmp/denied"
hash=$saved_hash
test ! -e events.db
test "$(run regular < "$tmp/data")" = 3
test -s events.db
