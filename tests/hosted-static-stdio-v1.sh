#!/usr/bin/env bash
set -euo pipefail
compiler="$1"; work=$(mktemp -d);trap 'rm -rf "$work"' EXIT
cat > "$work/guest.atto" <<'ATTO'
pub fnc main(): int {
 stdio.print("a",42,true);stdio.println("a",42,true);stdio.log("a",42,true);
 stdio.print();stdio.println();stdio.log();stdio.log("a","","b");
 stdio.print("\u0000","é","😀");stdio.log(-9223372036854775808,9223372036854775807);
 return 42;
}
ATTO
cat > "$work/host.c" <<'C'
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
extern int64_t atto_guest_main(void);
int atto_host_stdout_record(const unsigned char *p,size_t n){
 static unsigned calls;
 if(!n||(getenv("FAIL_SECOND")&&++calls==2))return 1;
 return fwrite(p,1,n,stdout)==n?0:1;
}
int main(void){return (int)atto_guest_main();}
C
"$compiler" emit-hosted-stdio-object-v1 "$work/guest.atto" > "$work/guest.o"
cc "$work/host.c" "$work/guest.o" -o "$work/guest"
printf 'a42truea42true\na 42 true\n\n\na  b\n\0é😀-9223372036854775808 9223372036854775807\n' > "$work/expected"
set +e
"$work/guest" > "$work/out"; status=$?
FAIL_SECOND=1 "$work/guest" > "$work/fail"; failed=$?
set -e
test "$status" = 42;test "$failed" = 74
cmp "$work/expected" "$work/out";printf a42true > "$work/prefix";cmp "$work/prefix" "$work/fail"
for body in 'stdio.log(1+2);' 'stdio.log(9223372036854775808);' 'stdio.log("a",);' 'stdio.log("\q");' 'stdio.out.write("a");';do
 printf 'fnc main():int{%s return 42;}' "$body" > "$work/bad.atto"
 if "$compiler" emit-hosted-stdio-object-v1 "$work/bad.atto" > "$work/bad.o";then exit 1;fi
 test ! -s "$work/bad.o"
done
if "$compiler" emit-object "$work/guest.atto" > "$work/pure.o";then exit 1;fi
test ! -s "$work/pure.o"
echo 'PASS Cranelift native linked guest, sink failure and six negative source programs'
