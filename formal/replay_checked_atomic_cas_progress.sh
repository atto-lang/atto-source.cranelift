#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
src=$(dirname -- "$0")/checked_atomic_cas_progress.smt2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
names=(partition retry_requires_interference retry_strict_rank_decrease remaining_nonnegative zero_budget_terminates_next_attempt no_interference_checked_success retry_witness aba_success_witness overflow_terminal_witness spurious_failure_breaks_rank_mutation)
for i in "${!names[@]}"; do
  printf '%s\n' "${names[i]}"
  if (( i < 6 )); then echo unsat; else echo sat; fi
done > "$work/expected"
solve() {
  timeout 60 z3 -smt2 "$1" > "$work/out" 2> "$work/err"
  test ! -s "$work/err"
  test "$(wc -l < "$work/out")" -eq 20
  awk 'NR%2==0 && $0!="sat" && $0!="unsat" {exit 1}' "$work/out"
  diff <(awk 'NR%2==1' "$work/out") <(printf '%s\n' "${names[@]}")
}
solve "$src"
diff "$work/expected" "$work/out"
mutate() {
  local old=$1 new=$2 target=$3
  awk -v old="$old" -v new="$new" '
    index($0,old) { p=index($0,old); tail=substr($0,p+length(old)); if(index(tail,old)) exit 3; $0=substr($0,1,p-1) new tail; count++ }
    { print }
    END { if(count!=1) exit 4 }
  ' "$src" > "$work/mutant.smt2"
  solve "$work/mutant.smt2"
  test "$(awk -v target="$target" '$0==target { getline; print }' "$work/out")" = sat
  printf 'MUTATION_DETECTED %s\n' "$target"
}
mutate '(= remaining_next (- remaining writes))' '(= remaining_next remaining)' retry_strict_rank_decrease
mutate '(=> (= writes 0) (= current observed))' 'true' retry_requires_interference
printf '%s\n' 'CAS_PROGRESS_PASS 6 UNSAT 4 SAT 2 MUTATIONS'
