#!/usr/bin/env bash
set -euo pipefail
model=${1:-verification/formal/identity-wire-framing.smt2}
test "$(git hash-object "$model")" = 5321f44443b367dfa56d440a6dabef41515cf4dc
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
check() {
  local name=$1 file=$2; shift 2
  timeout 30s z3 -smt2 "$file" > "$work/$name.out" 2> "$work/$name.err"
  test ! -s "$work/$name.err"
  printf '%s\n' "$@" > "$work/$name.expected"
  diff -u "$work/$name.expected" "$work/$name.out"
  echo "WIRE_FRAMING_PASS $name"
}
mutate() {
  local name=$1 old=$2 new=$3; shift 3
  awk -v old="$old" -v new="$new" '
    { line=$0; pos=index(line,old); if(pos){
      count++; rest=substr(line,pos+length(old)); if(index(rest,old)) exit 2;
      line=substr(line,1,pos-1) new rest;
    } print line }
    END { if(count!=1) exit 3 }
  ' "$model" > "$work/$name.smt2"
  check "$name" "$work/$name.smt2" "$@"
}
z3 --version
check baseline "$model" unsat unsat unsat unsat unsat sat sat sat sat
mutate truncated-prefix '(concat (b0 v) (b1 v) (b2 v) (b3 v))' '((_ zero_extend 16) ((_ extract 15 0) v))' unsat sat unsat unsat unsat sat sat sat sat
mutate wrapped-admission '(and (bvule used cap) (bvule amount (bvsub cap used)))' '(bvule (bvadd used amount) cap)' unsat unsat sat sat unsat sat sat unsat sat
mutate signed-middle-byte '((_ zero_extend 24) b)' '((_ sign_extend 24) b)' sat unsat unsat unsat unsat sat sat sat sat
mutate bad-decode '(bvshl ((_ zero_extend 24) b) #x00000010)' '(bvshl ((_ zero_extend 24) b) #x00000008)' sat unsat unsat unsat unsat sat sat sat sat
echo WIRE_FRAMING_PASS_5_UNSAT_4_SAT_4_MUTANTS
