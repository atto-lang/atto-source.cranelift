"""Finite partial-order oracle against the existing actor trace v2 checker."""
from itertools import permutations
from pathlib import Path
import importlib.util

ROOT = Path(__file__).resolve().parents[1]
paths = [p for p in (ROOT / "tests/check_actor_trace_v2.py",
                     ROOT / "scripts/check_actor_trace_v2.py") if p.is_file()]
if len(paths) != 1:
    raise RuntimeError("expected exactly one canonical checker")
spec = importlib.util.spec_from_file_location("actor_trace_checker", paths[0])
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)

def event(kind, **fields):
    return dict(kind=kind, actor_id="a", generation=1, **fields)

SPAWN = event("actor_spawn", serial=True)
SEND = event("send_accept", message_id="m")
START = event("receive_start", message_id="m", receiver_id="r")
FINISH = event("receive_complete", message_id="m", receiver_id="r")
CLOSE = event("actor_close")
RETIRE = event("actor_retire")
ADMIT = event("control_admit")
DISPATCH = event("control_dispatch")
DISCARD = event("message_discard", message_id="m")
ENTER = event("critical_write_enter", receiver_id="r")
EXIT = event("critical_write_exit", receiver_id="r")

def receipt(rows):
    return dict(schema="atto.actor-trace.v2", complete=True,
                producer=dict(backend="reference", subject="reference_model",
                              emission="online_linearization_points"),
                events=[dict(row, seq=i) for i, row in enumerate(rows)])

def before(pos, *chain):
    return all(pos[a] < pos[b] for a, b in zip(chain, chain[1:]))

def oracle_data(pos):
    return (before(pos, "actor_spawn","send_accept","receive_start","receive_complete","actor_retire")
            and before(pos,"send_accept","actor_close","actor_retire"))

def oracle_control(pos):
    return (before(pos,"actor_spawn","send_accept","message_discard","actor_retire")
            and before(pos,"actor_spawn","control_admit","control_dispatch","actor_retire")
            and before(pos,"send_accept","control_dispatch")
            and before(pos,"send_accept","actor_close","actor_retire")
            and before(pos,"control_admit","actor_close")
            and (before(pos,"control_dispatch","message_discard") or
                 before(pos,"actor_close","message_discard")))

def oracle_lock(pos):
    return (oracle_data(pos) and before(pos,"receive_start","critical_write_enter",
                                      "critical_write_exit","receive_complete"))

def run():
    total = valid = 0
    for label, rows, oracle in [
        ("data", [SPAWN,SEND,START,FINISH,CLOSE,RETIRE], oracle_data),
        ("control", [SPAWN,SEND,ADMIT,DISPATCH,DISCARD,CLOSE,RETIRE], oracle_control),
        ("write_lock", [SPAWN,SEND,START,ENTER,EXIT,FINISH,CLOSE,RETIRE], oracle_lock),
    ]:
        checked = accepted = 0
        for perm in permutations(rows):
            pos = {r["kind"]: i for i,r in enumerate(perm)}
            expected = oracle(pos)
            try:
                checker.verify_trace(receipt(perm))
                actual = True
            except checker.TraceViolation:
                actual = False
            if expected != actual:
                raise RuntimeError(f"{label}: expected {expected} for {list(pos)}")
            checked += 1
            accepted += int(actual)
        if not 0 < accepted < checked:
            raise RuntimeError("vacuous scenario")
        total += checked
        valid += accepted
        print(label, "checked", checked, "accepted", accepted)
    if total != 46080:
        raise RuntimeError("wrong enumeration size")
    # Explicit negative witnesses, distinct from ordering permutations.
    base = [SPAWN,SEND,START,FINISH,CLOSE,RETIRE]
    invalid = [
        [SPAWN,SEND,START,dict(FINISH, generation=2),CLOSE,RETIRE],
        [SPAWN,SEND,START,dict(FINISH, message_id="other"),CLOSE,RETIRE],
        [SPAWN,SEND,START,FINISH,FINISH,CLOSE,RETIRE],
        [SPAWN,SEND,ADMIT,START,FINISH,DISPATCH,CLOSE,RETIRE],
        [SPAWN,SEND,START,ENTER,FINISH,EXIT,CLOSE,RETIRE],
        [SPAWN,SEND,START,FINISH,CLOSE],
    ]
    checker.verify_trace(receipt(base))
    for rows in invalid:
        try:
            checker.verify_trace(receipt(rows))
        except checker.TraceViolation:
            continue
        raise RuntimeError("negative witness accepted")
    print("ACTOR_TRACE_LIFECYCLE_REFERENCE_PASS", total, valid, len(invalid))

if __name__ == "__main__":
    run()
