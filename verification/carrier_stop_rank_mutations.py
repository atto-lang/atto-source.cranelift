"""Execute actual weakened STOP transitions and ranking definitions."""
from pathlib import Path
import subprocess

MODEL = Path('formal/CarrierStopQuiescenceRank.smt2')
EXPECTED = ['unsat'] * 10 + ['sat'] * 7
MUTANTS = (
    ('claim_without_precheck', '(and (> (q s) 0) (> (p s) 0) (= t (claim s)))', '(and (> (q s) 0) (= t (claim s)))', 1),
    ('remove_empty_queue', '(and (> (q s) 0) (= t (remove-other s)))', '(= t (remove-other s))', 1),
    ('settle_without_receipt', '(and (> (d s) 0) (= t (settle-own s)))', '(= t (settle-own s))', 1),
    ('exit_busy_worker', '(and (> (w s) (+ (r s) (p s))) (= t (exit s)))', '(and (> (w s) 0) (= t (exit s)))', 1),
    ('return_with_debt', '(and (not (returned s)) (= (q s) 0) (= (d s) 0) (= t (return-own s)))', '(and (not (returned s)) (= (q s) 0) (= t (return-own s)))', 1),
    ('return_with_queue', '(and (not (returned s)) (= (q s) 0) (= (d s) 0) (= t (return-own s)))', '(and (not (returned s)) (= (d s) 0) (= t (return-own s)))', 1),
    ('underweight_queue_rank', '(* 2 (q s))', '(q s)', 3),
    ('disabled_progress_choice', '(ite (> (q s) 0) (remove-own s)', '(ite (> (q s) 0) (settle-own s)', 8),
    ('double_settle_at_zero', '(and (> (d s) 0) (= t (settle-own s)))', '(and (>= (d s) 0) (= t (settle-own s)))', 1),
    ('exit_with_precheck', '(and (> (w s) (+ (r s) (p s))) (= t (exit s)))', '(and (> (w s) (r s)) (= t (exit s)))', 1),
    ('rank_ignores_return', '(p s) (ite (returned s) 0 1)))', '(p s)))', 3),
    ('physical_ignores_peer', '(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (o s) (w s) (p s)) 0))', '(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (w s) (p s)) 0))', 4),
    ('choose_exit_before_abandon', '(ite (> (p s) 0) (abandon s)', '(ite (> (p s) 0) (exit s)', 8),
)


def solve(source):
    p = subprocess.run(['z3', '-in', '-smt2'], input=source, text=True,
                       capture_output=True, timeout=60, check=True)
    result = p.stdout.splitlines()
    if p.stderr or len(result) != len(EXPECTED) or any(x not in ('sat', 'unsat') for x in result):
        raise RuntimeError(f'invalid solver transcript: {p.stderr!r} {result!r}')
    return result


def main():
    original = MODEL.read_text()
    if solve(original) != EXPECTED:
        raise RuntimeError('baseline mismatch')
    for name, old, new, query in MUTANTS:
        if original.count(old) != 1 or old == new or EXPECTED[query - 1] != 'unsat':
            raise RuntimeError('invalid mutation: ' + name)
        if solve(original.replace(old, new))[query - 1] != 'sat':
            raise RuntimeError('undetected mutation: ' + name)
        print('STOP_RANK_MUTANT_DETECTED', name, query)
    print('STOP_RANK_MUTATION_PASS 10 UNSAT 7 SAT 13 MUTANTS')


if __name__ == '__main__':
    main()
