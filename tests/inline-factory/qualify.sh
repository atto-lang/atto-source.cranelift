set -euo pipefail
compiler=$(realpath "$1"); harness=$(realpath "$2")
work=$(mktemp -d);trap 'rm -rf "$work"' EXIT
wraps=(-Wl,--wrap=malloc -Wl,--wrap=calloc -Wl,--wrap=realloc -Wl,--wrap=aligned_alloc -Wl,--wrap=posix_memalign -Wl,--wrap=_Znwm -Wl,--wrap=_Znam -Wl,--wrap=_ZnwmSt11align_val_t -Wl,--wrap=_ZnamSt11align_val_t)
cat > "$work/control.cpp" <<'CPP'
#include <cstdlib>
#include <cstdio>
#include <new>
int atto_guest_entry(){void* p=std::malloc(32);if(!p)return 1;void* q=::operator new(32);::operator delete(q);std::free(p);std::puts("42");return 0;}
CPP
for cxx in g++ clang++; do
 "$cxx" -O0 -std=c++20 -c "$work/control.cpp" -o "$work/control.o"
 "$cxx" -std=c++20 "$harness/observer.cpp" "$work/control.o" "${wraps[@]}" -o "$work/control"
 test "$("$work/control" 2)" = $'42\nDIRECT_ALLOC_CALLS=2'
 if "$work/control" 0;then exit 1;fi
done
factory='fnc make_adder(int offset):fnc(int)->int{return |n|:int -> n+offset;}'
positive=0;traps=0;denied=0;linked=0
run(){
 local id=$1 expected=$2 source=$3
 printf '%s\n' "$source" > "$work/$id.atto"
 "$compiler" emit-object "$work/$id.atto" > "$work/$id.o"
 test -s "$work/$id.o"
 nm -u "$work/$id.o" > "$work/undef";test ! -s "$work/undef"
 if [[ "$expected" == 42 ]]; then
   test "$("$compiler" run "$work/$id.atto")" = 42
   positive=$((positive+1));flag=0
 else
   traps=$((traps+1));flag=1
 fi
 for cxx in g++ clang++;do
   "$cxx" -std=c++20 -O2 -DEXPECT_TRAP="$flag" "$harness/observer.cpp" "$harness/driver.cpp" "$work/$id.o" "${wraps[@]}" -o "$work/guest"
   test "$("$work/guest" 0)" = "$(printf '%s\nDIRECT_ALLOC_CALLS=0' "$expected")"
   linked=$((linked+1))
 done
 echo "CRANELIFT_FACTORY_PASS $id $expected"
}
run independent 42 "$factory pub fnc main():int{val a=make_adder(1);val b=make_adder(10);return a(21)+b(10);}"
run repeat 42 "$factory pub fnc main():int{val a=make_adder(1);return a(20)+a(20);}"
run two-capture 42 'fnc make_linear(int slope,int bias):fnc(int)->int{return |n|:int -> n*slope+bias;} pub fnc main():int{val f=make_linear(2,2);return f(20);}'
run unused-trap trap 'fnc make_adder(int offset,int unused):fnc(int)->int{return |n|:int -> n+offset;} pub fnc main():int{val f=make_adder(1,9223372036854775807+1);return f(41);}'
run capture-trap trap "$factory pub fnc main():int{val a=make_adder(9223372036854775807);return a(1);}"
run nested 42 "$factory pub fnc main():int{val a=make_adder(1);val b=make_adder(2);return a(b(39));}"
run nested-repeat 42 "$factory pub fnc main():int{val a=make_adder(1);return a(a(40));}"
run nested-trap trap "$factory pub fnc main():int{val a=make_adder(1);val b=make_adder(9223372036854775807);return a(b(1));}"
for tail in 'val a=make_adder(1);return a;' 'val a=make_adder(true);return a(41);' 'val a=make_adder(1);return a(41,1);' 'val a=make_adder(1);val b=a;return a(41);' 'val a=make_adder(1);return a(other(41));' 'val a=make_adder(1);return a(a());' 'val a=make_adder(1);return other(41);';do
 printf '%s pub fnc main():int{%s}\n' "$factory" "$tail" > "$work/bad.atto"
 status=0;"$compiler" emit-object "$work/bad.atto" > "$work/bad.o" 2> "$work/err" || status=$?
 test "$status" = 1;test ! -s "$work/bad.o";test -s "$work/err"
 denied=$((denied+1))
done
test "$positive" = 5;test "$traps" = 3;test "$denied" = 7;test "$linked" = 16
echo "CRANELIFT_INLINE_FACTORY_PASS positives=$positive traps=$traps denials=$denied linked=$linked controls=2"
