#!/usr/bin/env bash
set -euo pipefail
test "$#" = 1
compiler="$(realpath "$1")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
count=0
while IFS='|' read -r expression expected; do
  printf 'pub fnc main(): int { return %s; }\n' "$expression" > main.atto
  "$compiler" emit-object main.atto > guest.o
  test -s guest.o
  readelf -h guest.o | grep -q 'Type:.*REL'
  cat > driver.c <<'C'
#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
  int64_t result=0;
  assert(oreslang_scalar_entry(0,0,0,0,&result)==0);
  assert(result==EXPECTED);
  return 0;
}
C
  for opt in 0 2; do
    clang -O"$opt" -Wall -Wextra -Werror "-DEXPECTED=($expected)" driver.c guest.o -o guest
    timeout 15s ./guest
    count=$((count+1))
  done
done <<'CASES'
1 * 4 + 3 * -4 + 2 * 2|-4
2 * 2 + 1 * 4 + 3 * -4|-4
16 * 32767 + 16 * 32767 + 16 * 32767|1572816
16 * -32767 + 16 * -32767 + 16 * -32767|-1572816
1 + 3 + 2|6
CASES
test "$count" -eq 10
echo "FEDERATED_SCALAR_CRANELIFT_EXECUTED=$count"
