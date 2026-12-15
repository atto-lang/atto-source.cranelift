#!/usr/bin/env bash
set -euo pipefail
compiler="$1"; cxx="$2"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
compile(){ "$compiler" emit-hosted-stdio-object-v1 "$1" > "$2"; }
cat > "$work/main.atto" <<'ATTO'
pub fnc main(): int {
  stdio.out.write_line("out");
  stdio.meta.write_line("é");
  process.stderr.write_line("err");
  process.stdmeta.write_line("😀");
  stdio.meta.write_line("");
  process.stdout.write_line("done");
  return 7;
}
ATTO
cat > "$work/provider.cpp" <<'CPP'
#include <array>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cerrno>
#include <unistd.h>
// Test-only explicit launcher contract, not a reactor or guest capability broker.
namespace {
struct Buffer { std::array<unsigned char,16384> bytes{}; std::size_t used=0,records=0; };
Buffer out,err,meta;
// Trusted test launcher supplies a dedicated fd only through explicit configuration.
const bool dedicated=std::getenv("TEST_META_BOUND")!=nullptr;
bool sealed=false;
std::size_t total=0,count=0;
int admit(Buffer& b,const unsigned char* p,std::size_t n){
  if(sealed||!n||n>16384-total||n>b.bytes.size()-b.used||count>=1024)return 1;
  std::memcpy(b.bytes.data()+b.used,p,n);b.used+=n;total+=n;++b.records;++count;return 0;
}
bool drain(const Buffer& b,int fd){
  std::size_t off=0;
  while(off<b.used){
    const auto n=::write(fd,b.bytes.data()+off,b.used-off);
    if(n<0&&errno==EINTR)continue;
    if(n<=0)return false;
    off+=static_cast<std::size_t>(n);
  }
  return true;
}
}
extern "C" long long atto_guest_main();
int main(){return static_cast<int>(atto_guest_main());}
extern "C" int atto_host_stdout_record(const unsigned char* p,std::size_t n){return admit(out,p,n);}
extern "C" int atto_host_stderr_record(const unsigned char* p,std::size_t n){return admit(err,p,n);}
extern "C" int atto_host_stdmeta_record(const unsigned char* p,std::size_t n){
  return admit(dedicated?meta:err,p,n);
}
extern "C" int atto_host_stdio_shutdown(int intended){
  if(sealed)return 74;
  sealed=true;
  const bool o=drain(out,1),e=drain(err,2),m=!dedicated||drain(meta,3);
  return intended?intended:(o&&e&&m?0:74);
}
CPP
compile "$work/main.atto" "$work/guest.o"
sed -e 's/stdio.meta/process.stdmeta/g' -e 's/process.stderr/stdio.err/g' "$work/main.atto" > "$work/alias.atto"
compile "$work/alias.atto" "$work/alias.o"
cmp "$work/guest.o" "$work/alias.o"
printf 'out\ndone\n' > "$work/expected-out"
printf 'err\n' > "$work/expected-err"
printf 'é\n😀\n\n' > "$work/expected-meta"
printf 'é\nerr\n😀\n\n' > "$work/expected-fallback"
for opt in 0 2; do
  "$cxx" -std=c++20 -Wall -Wextra -Werror -pedantic -O"$opt" "$work/guest.o" "$work/provider.cpp" -o "$work/guest"
  rc=0; TEST_META_BOUND=1 timeout 10s "$work/guest" > "$work/out" 2> "$work/err" 3> "$work/meta" || rc=$?
  test "$rc" = 7; cmp "$work/expected-out" "$work/out"; cmp "$work/expected-err" "$work/err"; cmp "$work/expected-meta" "$work/meta"
  rc=0; env -u TEST_META_BOUND timeout 10s "$work/guest" > "$work/out" 2> "$work/err" 3> "$work/meta" || rc=$?
  test "$rc" = 7; cmp "$work/expected-out" "$work/out"; cmp "$work/expected-fallback" "$work/err"; test ! -s "$work/meta"
  rc=0; env -u TEST_META_BOUND timeout 10s "$work/guest" > "$work/out" 2> "$work/err" 3>&- || rc=$?
  test "$rc" = 7; cmp "$work/expected-out" "$work/out"; cmp "$work/expected-fallback" "$work/err"
  rc=0; TEST_META_BOUND=1 timeout 10s "$work/guest" > "$work/out" 2> "$work/err" 3> /dev/full || rc=$?
  test "$rc" = 7; cmp "$work/expected-out" "$work/out"; cmp "$work/expected-err" "$work/err"
done
sed 's/return 7/return 0/' "$work/main.atto" > "$work/zero.atto"
compile "$work/zero.atto" "$work/zero.o"
"$cxx" -std=c++20 -O2 "$work/zero.o" "$work/provider.cpp" -o "$work/zero"
rc=0; TEST_META_BOUND=1 timeout 10s "$work/zero" > "$work/out" 2> "$work/err" 3> /dev/full || rc=$?
test "$rc" = 74; cmp "$work/expected-out" "$work/out"; cmp "$work/expected-err" "$work/err"
rc=0; env -u TEST_META_BOUND timeout 10s "$work/zero" > "$work/out" 2> /dev/full 3>&- || rc=$?
test "$rc" = 74; cmp "$work/expected-out" "$work/out"
sed 's/atto_host_stdmeta_record/unused_metadata_symbol/' "$work/provider.cpp" > "$work/no-meta.cpp"
if "$cxx" -std=c++20 "$work/guest.o" "$work/no-meta.cpp" -o "$work/no-meta" 2>/dev/null; then exit 1; fi
for body in 'stdio.meta.read_line();' 'stdio.meta.write_line(4);' 'process.meta.write_line("x");' 'stdio.stdmeta.write_line("x");' 'stdio.meta.write_line("a","b");' 'stdio.meta.write_line();' 'let int stdio=0;stdio.meta.write_line("x");'; do
  printf 'pub fnc main(): int { %s return 0; }\n' "$body" > "$work/bad.atto"
  if compile "$work/bad.atto" "$work/bad.o"; then exit 1; fi
done
printf 'pub fnc main(): int { stdio.meta.write_line("%0256d"); return 0; }\n' 0 > "$work/large.atto"
if compile "$work/large.atto" "$work/large.o"; then exit 1; fi
echo 'NATIVE_TRIPLE_STDIO_GUEST_PASS bound_fallback_failure=10 negatives=8 missing_capability=1'
