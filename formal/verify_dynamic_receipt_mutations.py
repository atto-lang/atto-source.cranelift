"""Mutation-sensitive replay of dynamic receipt induction and diagnostic bounds."""
from pathlib import Path
import hashlib
import subprocess

ROOT = Path(__file__).resolve().parent
MODELS = (
    ('ReceiptAdmissionRetirementInduction.smt2', 'a52759de94f1843e4fc2d6946185087ace541f5e', 13, 9, (
        ('late_admit', '(and (not (closed s)) (= (phase s) 0))', '(= (phase s) 0)', 10),
        ('readmit', '(and (not (closed s)) (= (phase s) 0))', '(not (closed s))', 2),
        ('lost_completion', '(ite failure 3 2)', '(phase s)', 3),
        ('lost_callback_credit', '(ite (= (owner s) 0) (err s) (credit s))', '(credit s)', 4),
        ('duplicate_credit', '(define-fun duplicate ((s State)) State s)', '(define-fun duplicate ((s State)) State (mk (closed s) (published s) (phase s) (owner s) (+ (credit s) 1)))', 5),
        ('lost_snapshot', '(ite (and (> (phase s) 0) (= (owner s) 0)) 2 (owner s))', '(owner s)', 6),
        ('early_publish', '(and (closed s) (not (published s)) (distinct (phase s) 1))', '(and (closed s) (not (published s)))', 7),
        ('lost_publish_credit', '(ite (= (owner s) 2) (err s) (credit s))', '(credit s)', 7),
    )),
    ('PhysicalReceiptDiagnosticBitvectors.smt2', 'd5f9ec177259a72443e11af05544d32953cc6334', 10, 6, (
        ('lost_retained_increment', '(ite (bvult k cap) (bvadd k (_ bv1 7)) k)', 'k', 3),
        ('retention_over_capacity', '(ite (bvult k cap) (bvadd k (_ bv1 7)) k)', '(ite (bvule k cap) (bvadd k (_ bv1 7)) k)', 2),
        ('early_suppression', '(and (= k cap) (bvult s limit))', '(bvult s limit)', 2),
        ('unchecked_suppression', '(and (= k cap) (bvult s limit))', '(= k cap)', 7),
        ('lost_suppression_increment', '(ite (and (= k cap) (bvult s limit)) (bvadd s (_ bv1 64)) s)', 's', 3),
        ('signed_retained_total', '((_ zero_extend 58) k)', '((_ sign_extend 58) k)', 9),
    )),
)


def solve(source, count):
    p = subprocess.run(['z3', '-in', '-smt2'], input=source, text=True,
                       capture_output=True, check=True, timeout=30)
    result = p.stdout.splitlines()
    if p.stderr or len(result) != count or any(v not in ('unsat', 'sat') for v in result):
        raise RuntimeError(('invalid solver transcript', p.stderr, result))
    return result


def main():
    detected = 0
    for name, expected_hash, unsat, sat, mutants in MODELS:
        data = (ROOT / name).read_bytes()
        actual = hashlib.sha1(b'blob ' + str(len(data)).encode() + b'\0' + data).hexdigest()
        if actual != expected_hash:
            raise RuntimeError(('unexpected model blob', name, actual))
        source = data.decode('utf-8')
        expected = ['unsat'] * unsat + ['sat'] * sat
        if solve(source, len(expected)) != expected:
            raise RuntimeError(('baseline mismatch', name))
        print('BASELINE', name, unsat, 'UNSAT', sat, 'SAT', actual)
        for label, old, new, obligation in mutants:
            if source.count(old) != 1 or old == new or not 1 <= obligation <= unsat:
                raise RuntimeError(('invalid mutation target', label))
            result = solve(source.replace(old, new, 1), len(expected))
            if result[obligation - 1] != 'sat':
                raise RuntimeError(('undetected mutation', label, result))
            detected += 1
            print('MUTANT_DETECTED', label, obligation)
    if detected != 14:
        raise RuntimeError(('unexpected mutation census', detected))
    print('DYNAMIC_RECEIPT_MUTATIONS_PASS 14 ABSTRACT_ONLY')


if __name__ == '__main__':
    main()
