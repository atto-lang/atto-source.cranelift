#!/bin/sh
# Compile one .atto program, run it and exit with the value of its main.
#   ATTO_NATIVE_RUNTIME=DIR scripts/run-nominal-main.sh COMPILER SOURCE
# Exits 1 if the compiler refuses the program and 125 if the program did not
# finish or returned something that is not an exit code.
set -u
[ "$#" -eq 2 ] || { echo "usage: $0 COMPILER SOURCE" >&2; exit 125; }
work=$(mktemp -d) || exit 125
trap 'rm -rf "$work"' EXIT
sh "$(dirname "$0")/compile-nominal-aot.sh" "$1" "$2" "$work/program" || exit 1
status=0
"$work/program" > "$work/printed" || status=$?
cat "$work/printed"
# A program with the whole runtime exits with main's value. 1 may also be a failed guest.
case $status in
    0) ;;
    1) exit 125 ;;
    *) exit "$status" ;;
esac
value=$(tail -n 1 "$work/printed")
case $value in
    '' | *[!0-9]* | ????*) echo "main returned $value" >&2; exit 125 ;;
esac
[ "$value" -le 255 ] || { echo "main returned $value" >&2; exit 125; }
exit "$value"
