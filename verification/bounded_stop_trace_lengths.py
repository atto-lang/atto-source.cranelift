"""Independent finite-state STOP trace-length oracle; no runtime refinement claim."""
from collections import Counter
from functools import lru_cache
from itertools import product


def rank(s):
    q, r, d, o, w, p, u = s
    return 2*q + r + d + o + w + p + u


def edges(s):
    q, r, d, o, w, p, u = s
    if q and p: yield 'claim', (q-1,r+1,d,o,w,p-1,u)
    if q and u: yield 'remove-own', (q-1,r,d+1,o,w,p,u)
    if q: yield 'remove-other', (q-1,r,d,o+1,w,p,u)
    if d: yield 'settle-own', (q,r,d-1,o,w,p,u)
    if o: yield 'settle-other', (q,r,d,o-1,w,p,u)
    if r: yield 'finish', (q,r-1,d,o,w,p,u)
    if p: yield 'abandon', (q,r,d,o,w,p-1,u)
    if w > r+p: yield 'exit', (q,r,d,o,w-1,p,u)
    if u and q == d == 0: yield 'return-own', (q,r,d,o,w,p,0)


def valid(s):
    q, r, d, o, w, p, u = s
    return (min(s) >= 0 and q <= 4 and w <= 4 and q+r+d+o <= 8
            and r+p <= w and u in (0,1) and (u or q == d == 0))


def verify(omit=None):
    @lru_cache(None)
    def lengths(s):
        outgoing = [(name,t) for name,t in edges(s) if name != omit]
        if not outgoing:
            if any(s): raise ValueError(('nonterminal deadlock', s))
            return frozenset((0,))
        result = set()
        for name,t in outgoing:
            if not valid(t) or rank(t) >= rank(s):
                raise ValueError(('invalid transition', name, s, t))
            result.update(1+n for n in lengths(t))
        return frozenset(result)

    counts = Counter()
    kinds = Counter()
    for s in product(range(5),range(5),range(9),range(9),range(5),range(5),range(2)):
        if not valid(s): continue
        q,_,_,_,_,p,_ = s
        expected = set(range(rank(s)-min(q,p), rank(s)+1))
        actual = lengths(s)
        if actual != expected:
            raise ValueError(('wrong length interval', s, sorted(actual), sorted(expected)))
        counts['states'] += 1
        counts['length_witnesses'] += len(actual)
        for name,_ in edges(s):
            if name != omit:
                counts['transitions'] += 1
                kinds[name] += 1
    return counts, kinds


def main():
    counts, kinds = verify()
    expected = Counter(states=4235, transitions=20382, length_witnesses=6570)
    if counts != expected or len(kinds) != 9:
        raise RuntimeError(('unexpected census', counts, kinds))
    print('STOP_TRACE_CENSUS', dict(counts), 'transition_types', len(kinds))
    for omit in ('claim','return-own','finish','settle-own','settle-other','exit','abandon'):
        try:
            verify(omit)
        except ValueError as exc:
            print('STOP_TRACE_MUTANT_DETECTED', omit, exc)
        else:
            raise RuntimeError('undetected omission: ' + omit)
    print('STOP_TRACE_BOUNDED_PASS 7 MUTANTS ABSTRACT_ONLY')


if __name__ == '__main__':
    main()
