"""Finite abstraction of the closed counted-select scalar-await fence.

This checks the abstract transition relation, not Rust parser or native code.
One scalar witness and one pending counted plan; positive counts retire all
Future witnesses in the plan, zero counts preserve them. Invalid actions
return denial and leave the abstract state unchanged.
"""
from collections import deque

ABSENT, LIVE, RETIRED = range(3)
NONE, INDEPENDENT, INCLUDES_SCALAR = range(3)
INITIAL = (ABSENT, NONE, 0)
ACTIONS = (
    "create_scalar", "plan_independent", "plan_with_scalar", "batch_zero",
    "batch_positive", "await_scalar", "await_default", "await_unknown",
)


def transition(state, action):
    f, pending, transfers = state
    if action == "create_scalar" and pending == NONE and f == ABSENT:
        return (LIVE, NONE, transfers), True
    if action == "plan_independent" and pending == NONE:
        return (f, INDEPENDENT, transfers), True
    if action == "plan_with_scalar" and pending == NONE and f == LIVE:
        return (f, INCLUDES_SCALAR, transfers), True
    if action == "batch_zero" and pending != NONE:
        return (f, NONE, transfers), True
    if action == "batch_positive" and pending != NONE:
        if pending == INCLUDES_SCALAR:
            return (RETIRED, NONE, transfers + 1), True
        return (f, NONE, transfers), True
    if action == "await_scalar" and pending == NONE and f == LIVE:
        return (RETIRED, NONE, transfers + 1), True
    if action == "await_default" and pending == NONE:
        return state, True
    return state, False


def verify():
    seen = {INITIAL}
    work = deque([INITIAL])
    checked = 0
    while work:
        state = work.popleft()
        f, pending, transfers = state
        assert 0 <= transfers <= 1
        assert (f == RETIRED) == (transfers == 1)
        assert pending != INCLUDES_SCALAR or f == LIVE
        for action in ACTIONS:
            successor, ok = transition(state, action)
            checked += 1
            if not ok:
                assert successor == state
            if pending != NONE and action in ("await_scalar", "await_default"):
                assert not ok
            if f != LIVE and action == "await_scalar":
                assert not ok
            if action == "await_unknown":
                assert not ok
            if f == RETIRED:
                assert successor[0] == RETIRED
            if ok and action == "batch_zero":
                assert successor == (f, NONE, transfers)
            if ok and action == "batch_positive" and pending == INCLUDES_SCALAR:
                assert successor == (RETIRED, NONE, 1)
            if successor not in seen:
                seen.add(successor)
                work.append(successor)
    assert seen == {
        (ABSENT, NONE, 0), (ABSENT, INDEPENDENT, 0), (LIVE, NONE, 0),
        (LIVE, INDEPENDENT, 0), (LIVE, INCLUDES_SCALAR, 0),
        (RETIRED, NONE, 1), (RETIRED, INDEPENDENT, 1),
    }
    print(f"PASS: {len(seen)} reachable states; {checked} transitions; affine/pending/zero/denial invariants")


if __name__ == "__main__":
    verify()
