#!/usr/bin/env bash
set -euo pipefail
compiler="$(realpath "$1")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > driver.c <<'C'
#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void){int64_t result=0;assert(oreslang_scalar_entry(0,0,0,0,&result)==0);assert(result==42);return 0;}
C
for d in '@x=42;' '@ x:int=42;' '@ int x=42;' 'int @x=42;' '@mut x=42;' '@ mut x:int=42;' 'int @ mut x=42;' 'val mut x=42;'; do
  printf 'pub fnc main():int{%s return x;}\n' "$d" > main.atto
  "$compiler" emit-object main.atto > guest.o 2> warning.log
  test -s guest.o
  if [[ "$d" == 'val mut x=42;' ]]; then test "$(grep -c 'warning\[redundant_mut\]' warning.log)" = 1; else test ! -s warning.log; fi
  for opt in 0 2; do
    clang -O"$opt" driver.c guest.o -o guest
    timeout 15s ./guest
  done
done
for d in '@x=1;set x<-42;return x;' 'val mut x=1;set x<-42;return x;' 'int @ int x=42;return x;' '@x=42;return @x;' '@x=1;@x=42;return x;'; do
  printf 'pub fnc main():int{%s}\n' "$d" > bad.atto
  if "$compiler" emit-object bad.atto > rejected.o 2> error.log; then exit 1; fi
  test ! -s rejected.o
done
echo CRANELIFT_LOCAL_SIGIL_NATIVE_PASS
