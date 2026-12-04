#!/usr/bin/env bash
set -euo pipefail
test "$#" = 1
compiler="$(realpath "$1")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > main.atto <<'ATTO'
fnc twice(int n): int { return n * 2; }
pub fnc main(): int { return twice(28); }
ATTO
cat > driver.c <<'C'
#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
 int64_t result=-1;
 assert(oreslang_scalar_entry(0,0,0,0,&result)==0);
 assert(result==56);
 return 0;
}
C
"$compiler" emit-object main.atto > guest.o
test -s guest.o
readelf -h guest.o | grep -q 'Type:.*REL'
for opt in 0 2; do
 clang -O"$opt" -Wall -Wextra -Werror driver.c guest.o -o guest
 timeout 15s ./guest
done
for body in 'return missing_name;' 'return true;' 'return twice(1,2);'; do
 printf 'fnc twice(int n): int { return n * 2; }\npub fnc main(): int { %s }\n' "$body" > invalid.atto
 status=0; "$compiler" emit-object invalid.atto > invalid.o 2> error || status=$?
 test "$status" = 1
 test ! -s invalid.o && test -s error
done
status=0; "$compiler" emit-object main.atto 123 > invalid.o 2> error || status=$?
test "$status" = 1
test ! -s invalid.o && test -s error
echo 'PASS standalone linked scalar object: two actual executions, four denials'
