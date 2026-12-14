#!/usr/bin/env bash
set -euo pipefail
src=${1:-verification/exceptional-cleanup/exceptional_cleanup.smt2}
test "$(git hash-object "$src")" = bfb099e76a37539d7bb09b8bd6fa8a29c2a73e33
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
expected=$(printf '%s\n' unsat unsat unsat unsat unsat unsat unsat unsat sat sat sat sat)
solve() {
  timeout 60 z3 -smt2 "$1" > "$work/out" 2> "$work/err"
  test ! -s "$work/err"
  test "$(wc -l < "$work/out")" -eq 12
  test "$(grep -Ec '^(sat|unsat)$' "$work/out")" -eq 12
}
solve "$src"
test "$(cat "$work/out")" = "$expected"
mutate() {
  local name=$1 old=$2 new=$3 obligation=$4
  awk -v old="$old" -v new="$new" '
    index($0,old) { p=index($0,old); tail=substr($0,p+length(old)); if(index(tail,old)) exit 3; $0=substr($0,1,p-1) new tail; count++ }
    { print }
    END { if(count!=1) exit 4 }
  ' "$src" > "$work/mutant.smt2"
  solve "$work/mutant.smt2"
  test "$(sed -n "${obligation}p" "$work/out")" = sat
  printf 'MUTATION_REJECTED %s obligation=%s\n' "$name" "$obligation"
}
mutate ignore-fault '(and running (not fault))' running 1
mutate transfer-on-fault '(ite (= m2 #b111) #b100 #b000)' '#b100' 2
mutate drop-transferred '(bvand m2 (bvnot transferred))' m2 3
mutate omit-discharge '(bvand mask (bvnot token))' mask 5
mutate forward-order '(ite (distinct (bvand mask #b100) #b000) #b100 (ite (distinct (bvand mask #b010) #b000) #b010 (bvand mask #b001)))' '(ite (distinct (bvand mask #b001) #b000) #b001 (ite (distinct (bvand mask #b010) #b000) #b010 (bvand mask #b100)))' 6
mutate skip-cleanup '(pick pending)' '#b000' 6
printf '%s\n' 'EXCEPTIONAL_CLEANUP_MODEL_PASS 8 UNSAT 4 SAT 6 MUTANTS ABSTRACT_ONLY'
