#!/usr/bin/env python3
"""Independent finite-state reference for the abstract continuation protocol."""
import argparse
import hashlib
import subprocess
from collections import deque
from pathlib import Path

# (phase, frame, pin, wake, receipt, acquired, released)
STATES = (
    (0,0,0,0,0,0,0), (1,1,0,0,0,0,0), (2,1,1,0,0,1,0),
    (3,1,1,1,0,1,0), (4,1,1,1,0,1,0), (5,1,1,1,1,1,0),
    (6,1,1,0,1,1,0), (7,1,1,0,1,1,0), (8,1,0,0,0,0,0),
    (8,1,1,0,0,1,0), (8,1,1,1,0,1,0), (9,1,0,0,0,0,0),
    (9,1,1,0,0,1,0), (10,1,0,0,0,0,0), (10,1,0,0,0,1,1),
    (11,1,0,0,1,1,1), (12,0,0,0,1,1,1), (13,0,0,0,0,1,1),
    (14,0,0,0,0,0,0), (14,0,0,0,0,1,1),
)
# (source state index, operation, destination state index); others stutter.
EDGES = (
    (0,0,1), (1,1,2), (2,2,3), (3,3,4), (4,4,5),
    (5,5,6), (5,6,7), (6,7,15), (7,7,15), (15,8,16), (16,9,17),
    (1,10,8), (2,10,9), (3,10,10), (4,10,10),
    (8,11,11), (9,11,12), (10,11,12), (11,12,13), (12,12,14),
    (13,13,18), (14,13,19),
)
CUR = 'phase frame pin wake receipt acquired released'.split()
NEXT = 'ns nf np nw nr na nd'.split()


def match(names, state):
    values = [str(v) if i in (0,5,6) else ('true' if v else 'false')
              for i,v in enumerate(state)]
    return '(and ' + ' '.join(f'(= {n} {v})' for n,v in zip(names,values)) + ')'


def overlay(states, edges):
    names = ['ref_' + n for n in CUR]
    decl = '\n'.join(f'(declare-const {n} {"Int" if i in (0,5,6) else "Bool"})'
                     for i,n in enumerate(names))
    table = '(or ' + ' '.join(match(names,s) for s in states) + ')'
    # Unconstrained fresh variables: prove both directions of exact invariant.
    out = [decl, f'(push) (assert (distinct (invariant {" ".join(names)}) {table})) (check-sat) (pop)']
    guards = [f'(and {match(CUR,states[a])} (= op {o}))' for a,o,b in edges]
    good = [f'(and {g} {match(NEXT,states[b])})' for g,(_,_,b) in zip(guards,edges)]
    stutter = '(and ' + ' '.join(f'(= {a} {b})' for a,b in zip(CUR,NEXT)) + ')'
    admitted = '(or ' + ' '.join(guards) + ')'
    transition = '(or ' + ' '.join(good) + f' (and (not {admitted}) {stutter}))'
    out.append(f'(push) (assert (or (distinct allowed {admitted}) (not {transition}))) (check-sat) (pop)')
    return '\n'.join(out) + '\n'


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--model', type=Path, required=True)
    p.add_argument('--z3', default='z3')
    args = p.parse_args()
    model = args.model.read_bytes()
    blob = hashlib.sha1(b'blob ' + str(len(model)).encode() + b'\0' + model).hexdigest()
    if blob != '567d88f5d98b281f0cf823bd70ea28a573fdc62d':
        raise SystemExit('unexpected shared model blob: ' + blob)
    assert len(set(STATES)) == 20 and len(EDGES) == 22
    assert len({(a,o) for a,o,b in EDGES}) == len(EDGES)
    reachable = {0}
    todo = deque([0])
    while todo:
        a = todo.popleft()
        for src, _, dest in EDGES:
            if src == a and dest not in reachable:
                reachable.add(dest)
                todo.append(dest)
    assert reachable == set(range(len(STATES)))
    assert {i for i in reachable if not any(a == i for a,_,_ in EDGES)} == {17,18,19}
    def solve(extra):
        result = subprocess.run([args.z3, '-in'], input=model + extra.encode(),
                                capture_output=True, check=True, timeout=60)
        if result.stderr:
            raise SystemExit(result.stderr.decode())
        lines = result.stdout.decode().splitlines()
        baseline = ('unsat '*10+'sat '*5+'unsat '*5+'sat '*16+'unsat '*4+'sat '*2+'unsat').split()
        assert lines[:43] == baseline and len(lines) == 45, lines
        return lines[43:]
    assert solve(overlay(STATES, EDGES)) == ['unsat','unsat']
    # Remove a reachable state without changing indices; use a fresh false state
    # in its slot. Mutate one admitted transition independently.
    altered_states = list(STATES)
    altered_states[8] = (8,1,0,0,0,1,1)
    assert solve(overlay(altered_states, EDGES))[0] == 'sat'
    altered_edges = list(EDGES)
    altered_edges[0] = (0,0,2)
    assert solve(overlay(STATES, altered_edges)) == ['unsat','sat']
    print('CONTINUATION_REACHABILITY_PASS states=20 admitted_edges=22 obligations=2 mutations=2')


if __name__ == '__main__':
    main()
