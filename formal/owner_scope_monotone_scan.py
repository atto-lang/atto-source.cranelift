"""Independent bounded reference for monotone scope ancestry scanning.

Discrete SC loads; immutable ancestry; each node becomes inactive at most once.
Not production Rust refinement or a weak-memory model.
"""
from itertools import product


def scan(cuts):
    for i, cut in enumerate(cuts):
        if cut <= i:
            return i
    return None


def verify():
    states = checks = skip_witnesses = success_then_cancel = 0
    for depth in range(1, 7):
        # Load i occurs at time i. Return occurs at depth. depth+1 means
        # cancellation has not occurred by return; 0 means initially inactive.
        for cuts in product(range(depth + 2), repeat=depth):
            states += 1
            observed = tuple(cut > i for i, cut in enumerate(cuts))
            failed = scan(cuts)
            accepted = failed is None
            initially_active = all(cut > 0 for cut in cuts)
            finally_active = all(cut > depth for cut in cuts)
            assert accepted == all(observed)
            checks += 1
            assert not accepted or initially_active
            checks += 1
            assert failed is None or cuts[failed] <= depth
            checks += 1
            assert failed is None or (all(observed[:failed]) and not observed[failed])
            checks += 1
            if accepted and not finally_active:
                success_then_cancel += 1
            if scan(cuts[:-1]) is None and not initially_active:
                skip_witnesses += 1
    # Nonmonotone trace: first node active at both loads, second becomes
    # active between first and second load. Removing monotonicity is unsound.
    trace = ((True, False), (True, True))
    assert all(trace[i][i] for i in range(2)) and not all(trace[0])
    assert skip_witnesses > 0 and success_then_cancel > 0
    return (states, checks, skip_witnesses, success_then_cancel)


if __name__ == '__main__':
    states, checks, skip, late = verify()
    print(f'OWNER_SCOPE_SCAN_REFERENCE_PASS states={states} checks={checks} '
          f'skip_witnesses={skip} success_then_cancel={late} reactivation_witnesses=1')
