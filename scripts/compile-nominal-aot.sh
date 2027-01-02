#!/bin/sh
# Compile one .atto program to a native executable.
#   ATTO_NATIVE_RUNTIME=DIR scripts/compile-nominal-aot.sh COMPILER SOURCE OUTPUT
# DIR holds NativeRecordRegion.c (atto-source.llvm: src/main/cpp/oreslang/runtime).
# The program prints main's value. A checked guest failure exits 1.
# A program that waits, or asks the host for files or variables, needs the whole program
# runtime: then DIR is in a full checkout, and main's value is the exit status instead.
# Units of measure exist only in the scalar compiler, so a program that defines
# some goes there and needs no runtime files.
set -eu
[ "$#" -eq 3 ] || { echo "usage: $0 COMPILER SOURCE OUTPUT" >&2; exit 2; }
runtime=${ATTO_NATIVE_RUNTIME:?set ATTO_NATIVE_RUNTIME to the native runtime directory}
[ -f "$runtime/NativeRecordRegion.c" ] || { echo "no NativeRecordRegion.c in $runtime" >&2; exit 2; }
# The compiler does not follow links, and macOS puts temporary files behind one.
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
source=$(cd "$(dirname "$2")" && pwd -P)/$(basename "$2")
# A file import needs a package. A program outside one becomes its own.
in_package() {
    directory=$(cd "$(dirname "$1")" && pwd -P)
    while [ ! -e "$directory/.atto.pkg.toml" ] && [ ! -e "$directory/.ores.pkg.toml" ]; do
        [ "$directory" != / ] || return 1
        directory=$(dirname "$directory")
    done
}
if grep -Eq '^import .*from ["'"'"']\./' "$source" && ! in_package "$source"; then
    mkdir "$work/package"
    cp "$(dirname "$source")"/*.atto "$work/package/"
    printf '[package]\nname = "program"\nversion = "0.0.0"\n' > "$work/package/.atto.pkg.toml"
    source=$work/package/$(basename "$source")
fi
if grep -Eq '^define unit ' "$source"; then
    "$1" emit-object "$source" > "$work/guest.o"
    cat > "$work/host.c" <<'C'
#include <stdint.h>
#include <stdio.h>
extern int32_t oreslang_scalar_entry(int64_t, int64_t, int64_t, int64_t, int64_t *);
int main(void) {
    int64_t value = 0;
    if (oreslang_scalar_entry(0, 0, 0, 0, &value) != 0) {
        fputs("guest failed\n", stderr);
        return 1;
    }
    printf("%lld\n", (long long)value);
    return 0;
}
C
    ${CC:-cc} -O1 "$work/host.c" "$work/guest.o" -o "$3"
    exit
fi
"$1" emit-hosted-nominal-object-v1 "$source" > "$work/guest.o"
if nm -g "$work/guest.o" | grep -q '[ _]ores_source_root_'; then
    link=$runtime/../../../../../scripts/build-native-source-cli.sh
    [ -f "$link" ] || { echo "this program needs the program runtime: $link is missing" >&2; exit 2; }
    bash "$link" "$work/guest.o" "$work/linked" > "$work/link.log" 2>&1 || { cat "$work/link.log" >&2; exit 1; }
    cp "$work/linked/native-cli" "$3"
    exit
fi
cat > "$work/host.c" <<'C'
#include <stdint.h>
#include <stdio.h>
extern int32_t oreslang_nominal_entry_v1(int64_t *);
int main(void) {
    int64_t value = 0;
    if (oreslang_nominal_entry_v1(&value) != 0) {
        fputs("guest failed\n", stderr);
        return 1;
    }
    printf("%lld\n", (long long)value);
    return 0;
}
C
# Text to code points lives in its own file in newer runtimes.
codec=$runtime/NativeStringArrayCodec.c
[ -f "$codec" ] || codec=
split=$runtime/NativeStringSplit.c
[ -f "$split" ] || split=
# Clocks and process identity.
process=$runtime/NativeProcessValues.c
[ -f "$process" ] || process=
${CC:-cc} -O1 -pthread -I "$runtime/.." -I "$runtime/../.." "$work/host.c" "$work/guest.o" \
    "$runtime/NativeRecordRegion.c" "$runtime/NativeIntArrayRegion.c" \
    "$runtime/NativeStringRegion.c" ${codec:+"$codec"} ${split:+"$split"} \
    ${process:+"$process"} -o "$3"
