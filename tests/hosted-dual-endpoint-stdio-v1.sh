#!/usr/bin/env bash
set -euo pipefail
compiler="$1"; cxx="$2"; root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
source="$root/tests/fixtures/stdio-dual-endpoint-v1/main.atto"
test "$(git hash-object "$source")" = 3f7e1c231231c4d85d1d22aace2e06743261e80b
cat > "$work/provider.cpp" <<'CPP'
#include <array>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
// Test-only host capability: bounded complete admission, then independent
// normal-exit drains. This is not a production reactor or scheduler adapter.
namespace {
struct Buffer { std::array<unsigned char,16384> bytes{}; std::size_t used=0,records=0; };
Buffer out,err;
bool sealed=false;
int admit(Buffer& b,const unsigned char* p,std::size_t n){
  if(sealed || !n || n>b.bytes.size()-b.used || b.records>=1024)return 1;
  std::memcpy(b.bytes.data()+b.used,p,n);b.used+=n;++b.records;return 0;
}
bool drain(Buffer& b,FILE* file){
  const bool written=std::fwrite(b.bytes.data(),1,b.used,file)==b.used;
  const bool flushed=std::fflush(file)==0;
  return written&&flushed;
}
}
extern "C" long long atto_guest_main();
int main(){return static_cast<int>(atto_guest_main());}
extern "C" int atto_host_stdout_record(const unsigned char* p,std::size_t n){return admit(out,p,n);}
extern "C" int atto_host_stderr_record(const unsigned char* p,std::size_t n){
  if(std::getenv("REJECT_STDERR"))return 1;
  return admit(err,p,n);
}
extern "C" int atto_host_stdio_shutdown(int intended){
  if(sealed)return 74;
  sealed=true;
  const bool stdout_ok=drain(out,stdout);
  const bool stderr_ok=drain(err,stderr);
  return intended!=0?intended:stdout_ok&&stderr_ok?0:74;
}
CPP
"$compiler" emit-hosted-stdio-object-v1 "$source" > "$work/guest.o"
"$compiler" emit-hosted-stdio-object-v1 "$source" > "$work/again.o"
cmp "$work/guest.o" "$work/again.o"
printf 'Hello\n' > "$work/expected-out"
printf 'Diagnostic\n' > "$work/expected-err"
for opt in 0 2; do
  "$cxx" -std=c++20 -Wall -Wextra -Werror -pedantic -O"$opt" "$work/guest.o" "$work/provider.cpp" -o "$work/guest"
  rc=0;timeout 10s "$work/guest" > "$work/out" 2> "$work/err" || rc=$?
  test "$rc" = 1;cmp "$work/expected-out" "$work/out";cmp "$work/expected-err" "$work/err"
  rc=0;REJECT_STDERR=1 timeout 10s "$work/guest" > "$work/out" 2> "$work/err" || rc=$?
  test "$rc" = 74;cmp "$work/expected-out" "$work/out";test ! -s "$work/err"
  echo "CRANELIFT_DUAL_ENDPOINT_GUEST_PASS O$opt exact_exit=1 rejected_stderr_exit=74"
done
# The generated code must not link without the explicitly supplied capabilities.
printf 'extern "C" long long atto_guest_main(); int main(){return static_cast<int>(atto_guest_main());}\n' > "$work/no-provider.cpp"
if "$cxx" -std=c++20 "$work/guest.o" "$work/no-provider.cpp" -o "$work/no-provider" 2>/dev/null;then exit 1;fi
for body in 'stdio.out.write_line();' 'stdio.err.write_line(42);' 'stdio.out.write_line("a","b");' 'stdio.in.write_line("a");' 'process.out.write_line("a");' 'stdio.err.write("a");' 'await stdio.err.write_line("a");' 'let int stdio=0;stdio.err.write_line("a");'; do
  printf 'pub fnc main(): int { %s return 1; }\n' "$body" > "$work/bad.atto"
  if "$compiler" emit-hosted-stdio-object-v1 "$work/bad.atto" > "$work/bad.o";then exit 1;fi
  test ! -s "$work/bad.o"
done
printf 'pub fnc main(): int { process.stdout.write_line("Hello"); process.stderr.write_line("Diagnostic"); return 1; }\n' > "$work/aliases.atto"
"$compiler" emit-hosted-stdio-object-v1 "$work/aliases.atto" > "$work/alias.o"
cmp "$work/guest.o" "$work/alias.o"
echo 'CRANELIFT_DUAL_ENDPOINT_NEGATIVES_PASS count=8 aliases=2 missing_provider=1'

# Real failing host descriptor. The test adapter must still drain the healthy
# peer, preserve an existing nonzero result, and not mask failure as exit zero.
printf 'pub fnc main(): int { stdio.out.write_line("Hello"); stdio.err.write_line("Diagnostic"); return 0; }\n' > "$work/zero.atto"
"$compiler" emit-hosted-stdio-object-v1 "$work/zero.atto" > "$work/zero.o"
"$cxx" -std=c++20 -Wall -Wextra -Werror -pedantic -O2 "$work/zero.o" "$work/provider.cpp" -o "$work/zero"
if [[ -c /dev/full ]]; then
  rc=0;timeout 10s "$work/zero" > /dev/full 2> "$work/err" || rc=$?
  test "$rc" = 74;cmp "$work/expected-err" "$work/err"
  rc=0;timeout 10s "$work/zero" > "$work/out" 2> /dev/full || rc=$?
  test "$rc" = 74;cmp "$work/expected-out" "$work/out"
  rc=0;timeout 10s "$work/guest" > /dev/full 2> "$work/err" || rc=$?
  test "$rc" = 1;cmp "$work/expected-err" "$work/err"
  rc=0;timeout 10s "$work/guest" > "$work/out" 2> /dev/full || rc=$?
  test "$rc" = 1;cmp "$work/expected-out" "$work/out"
  echo 'CRANELIFT_DUAL_ENDPOINT_REAL_SINK_FAILURE_PASS cases=4'
else
  echo 'CRANELIFT_DUAL_ENDPOINT_REAL_SINK_FAILURE_UNAVAILABLE'
fi
# Mixed aliases, empty line and NUL must preserve per-endpoint record ordering.
cat > "$work/mixed.atto" <<'ATTO'
pub fnc main(): int {
  stdio.out.write_line("A");
  process.stderr.write_line("B");
  process.stdout.write_line("");
  stdio.err.write_line("C");
  stdio.out.write_line("\u0000é");
  return 1;
}
ATTO
"$compiler" emit-hosted-stdio-object-v1 "$work/mixed.atto" > "$work/mixed.o"
"$cxx" -std=c++20 -Wall -Wextra -Werror -pedantic -O2 "$work/mixed.o" "$work/provider.cpp" -o "$work/mixed"
rc=0;timeout 10s "$work/mixed" > "$work/out" 2> "$work/err" || rc=$?
test "$rc" = 1
printf 'A\n\n\000é\n' > "$work/expected-mixed-out"
printf 'B\nC\n' > "$work/expected-mixed-err"
cmp "$work/expected-mixed-out" "$work/out"
cmp "$work/expected-mixed-err" "$work/err"
echo 'CRANELIFT_DUAL_ENDPOINT_MIXED_ALIAS_PASS'
