"""Replay the exact public STOP model, trace theorem and negative controls."""
import hashlib
import pathlib
import subprocess
import sys

BASE_SHA = '780a90fbeaf71d6d138df4c206ff361797d2989d'
TRACE_SHA = '378398f5600021cc226c67a61cced434a2bd4303'
EXPECTED = ['unsat'] * 10 + ['sat'] * 7 + ['unsat'] * 10 + ['sat'] * 2
MUTANTS = (
    ('credit-max', '(<= (q s) (p s))', '(>= (q s) (p s))', (6, 7)),
    ('claim-ignored', '(ite (= t (claim s)) 1 0)', '(ite (= t (claim s)) 0 0)', (4, 9)),
    ('slow-as-fast', '(ite (> (credit s) 0) (claim s) (choose s))', '(choose s)', (6,)),
    ('trace-no-claim', '(+ claims (claim-bit x y))', 'claims', (9,)),
)


def read_pinned(path, expected):
    data = path.read_bytes()
    actual = hashlib.sha1(b'blob ' + str(len(data)).encode('ascii') + b'\0' + data).hexdigest()
    if actual != expected:
        raise RuntimeError(f'{path}: unexpected blob {actual}')
    return data.decode('utf-8')


def solve(source):
    result = subprocess.run(['z3', '-in', '-smt2'], input=source, text=True,
                            capture_output=True, timeout=60, check=True)
    if result.stderr or not result.stdout:
        raise RuntimeError(f'Unexpected solver output: {result.stderr!r}')
    lines = result.stdout.splitlines()
    if len(lines) != len(EXPECTED) or any(x not in ('sat', 'unsat') for x in lines):
        raise RuntimeError(f'Invalid solver results: {lines!r}')
    return lines


def main():
    root = pathlib.Path(sys.argv[1]) if len(sys.argv) == 2 else pathlib.Path(__file__).resolve().parents[1] / 'formal'
    base = read_pinned(root / 'CarrierStopQuiescenceRank.smt2', BASE_SHA)
    trace = read_pinned(root / 'CarrierStopTraceLength.smt2', TRACE_SHA)
    if solve(base + trace) != EXPECTED:
        raise RuntimeError('Baseline proof failed')
    print('BASELINE: 20 UNSAT, 9 SAT')
    for name, before, after, expected_changes in MUTANTS:
        if trace.count(before) != 1:
            raise RuntimeError(f'{name}: ambiguous mutation target')
        expected = EXPECTED.copy()
        for index in expected_changes:
            expected[17 + index - 1] = 'sat'
        if solve(base + trace.replace(before, after, 1)) != expected:
            raise RuntimeError(f'{name}: incorrect negative-control result')
        print(f'MUTANT {name}: detected at {expected_changes}')
    print('PASS: exact pinned STOP trace proof and four mutation controls')


if __name__ == '__main__':
    main()
