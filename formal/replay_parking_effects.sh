#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
root=$(cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
solve() {
  timeout 60 z3 -smt2 "$1" > "$work/out" 2> "$work/err"
  test ! -s "$work/err"
}
check() {
  local model=$1; shift
  printf '%s\n' "$@" > "$work/expected"
  solve "$root/$model"
  diff -u "$work/expected" "$work/out"
}
mutate() {
  local model=$1 old=$2 new=$3 index=$4
  awk -v old="$old" -v new="$new" '
    index($0,old) { p=index($0,old); tail=substr($0,p+length(old)); if(index(tail,old)) exit 3; $0=substr($0,1,p-1) new tail; count++ }
    { print }
    END { if(count!=1) exit 4 }
  ' "$root/$model" > "$work/mutant.smt2"
  solve "$work/mutant.smt2"
  awk '$0!="sat" && $0!="unsat" {exit 1}' "$work/out"
  test "$(wc -l < "$work/out")" -eq 8
  test "$(sed -n "${index}p" "$work/out")" = sat
}
check ParkingClosureThreeCallable.smt2 unsat unsat unsat sat
check ParkingWorklistInvariants.smt2 unsat unsat unsat unsat unsat unsat sat sat
mutate ParkingWorklistInvariants.smt2 '(define-fun joined () (_ BitVec 3) (bvor a b))' '(define-fun joined () (_ BitVec 3) a)' 4
mutate ParkingWorklistInvariants.smt2 '(define-fun next-q () Int (+ (- q 1) k))' '(define-fun next-q () Int (+ q k))' 5
printf '%s\n' 'PARKING_EFFECTS_PASS 9 UNSAT 3 SAT 2 MUTATIONS'
