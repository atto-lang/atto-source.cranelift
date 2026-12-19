#!/usr/bin/env python3
"""Bounded upgrade admission reference; not a backend or production store proof."""
from dataclasses import dataclass, replace
from collections import deque, Counter
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path


def require(ok, message):
    if not ok:
        raise AssertionError(message)


@dataclass(frozen=True)
class State:
    epoch: int = 1
    active: bool = True
    revision: int = 0
    code: int = 1
    schema: int = 1
    phase: int = 0  # absent, intent, receipt, committed checkpoint
    effects: int = 0
    ack: bool = False
    ticket: tuple = ()


def transitions(s, mutant=""):
    def change(**kw):
        return replace(s, revision=s.revision + 1, **kw)
    if s.active:
        yield "crash", replace(s, active=False)
        if s.code == 1:
            yield "prepare", replace(s, ticket=(s.epoch, s.revision, s.code))
        if s.phase == 0:
            yield "intent", change(phase=1)
        if s.phase == 1 and s.effects == 1:
            yield "receipt", change(phase=2)
        if s.phase == 2:
            yield "checkpoint", change(phase=3)
        if not s.ack and (s.phase == 3 or mutant == "early_ack"):
            yield "ack", change(ack=True)
        if s.ticket and s.code == 1:
            epoch, revision, code = s.ticket
            if ((epoch == s.epoch or mutant == "ignore_epoch")
                    and (revision == s.revision or mutant == "ignore_revision")
                    and code == s.code
                    and (s.phase in (0, 3) or mutant == "pending_upgrade")):
                yield "upgrade", change(
                    code=2, schema=1 if mutant == "split_publish" else 2,
                    phase=0 if mutant == "erase_history" else s.phase)
    elif s.epoch < 3:
        yield "recover", replace(s, active=True, epoch=s.epoch + 1)
    # An external request can complete after a crash. Stable provider operation
    # identity is abstracted as one immutable logical effect, independent of code.
    if s.phase == 1 and (s.effects == 0 or mutant == "duplicate_effect"):
        yield "provider", replace(s, effects=s.effects + 1)


def valid(s, op, t):
    if t.code != t.schema or t.code not in (1, 2):
        return False
    if not (0 <= t.effects <= 1 and 0 <= t.phase <= 3):
        return False
    if t.phase < s.phase or t.effects < s.effects or t.code < s.code:
        return False
    if t.phase == 0 and t.effects or t.phase >= 2 and t.effects != 1:
        return False
    if t.ack and t.phase != 3 or s.ack and not t.ack:
        return False
    durable = {"intent", "receipt", "checkpoint", "ack", "upgrade"}
    if t.revision != s.revision + (op in durable):
        return False
    if op in durable and not s.active:
        return False
    if t.epoch != s.epoch + (op == "recover"):
        return False
    if op == "upgrade":
        return (s.ticket == (s.epoch, s.revision, s.code)
                and s.phase in (0, 3) and s.code == 1
                and t.code == 2 and t.phase == s.phase
                and t.effects == s.effects and t.ack == s.ack)
    return t.code == s.code and t.schema == s.schema


def explore():
    initial = State()
    queue = deque([initial])
    seen = {initial}
    witnesses = {}
    coverage = Counter()
    edges = 0
    mutants = ("ignore_epoch", "ignore_revision", "pending_upgrade",
               "split_publish", "erase_history", "early_ack", "duplicate_effect")
    while queue:
        s = queue.popleft()
        for op, t in transitions(s):
            require(valid(s, op, t), ("normal invariant", s, op, t))
            edges += 1
            if op == "upgrade":
                coverage["upgrade_before_effect" if s.phase == 0 else "upgrade_after_checkpoint"] += 1
            if op == "provider" and not s.active:
                coverage["late_provider"] += 1
            if op == "recover" and s.phase == 1 and s.effects:
                coverage["recover_uncertain"] += 1
            if op == "ack" and s.code == 2:
                coverage["ack_after_upgrade"] += 1
            if t not in seen:
                seen.add(t)
                queue.append(t)
        for mutant in mutants:
            for op, t in transitions(s, mutant):
                if not valid(s, op, t):
                    witnesses.setdefault(mutant, {"operation": op, "before": repr(s), "after": repr(t)})
    require(set(witnesses) == set(mutants), ("undetected mutation", witnesses))
    require(len(coverage) == 5 and all(coverage.values()), ("missing coverage", coverage))
    return {"states": len(seen), "transitions": edges, "coverage": dict(coverage),
            "negative_controls": witnesses}


def connect(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA synchronous=FULL")
    return db


def migrate(db, ticket):
    # All fields and the exact old revision/epoch are checked and published
    # in ONE transaction. A stable operation receipt is not rewritten.
    epoch, revision, code = ticket
    db.execute("BEGIN IMMEDIATE")
    changed = db.execute(
        "UPDATE workflow SET code=2,schema=2,revision=revision+1 "
        "WHERE id=1 AND active=1 AND epoch=? AND revision=? AND code=? "
        "AND code=1 AND schema=1 AND phase IN (0,3) AND revision<9223372036854775807",
        (epoch, revision, code)).rowcount
    return changed


def worker(path, boundary):
    db = connect(path)
    require(migrate(db, (1, 7, 1)) == 1, "worker admission")
    if boundary == "before_commit":
        os._exit(71)
    db.execute("COMMIT")
    os._exit(72)


def row(db):
    return db.execute("SELECT epoch,active,revision,code,schema,phase,receipt FROM workflow").fetchone()


def storage_test():
    with tempfile.TemporaryDirectory() as tmp:
        path = str(Path(tmp) / "workflow.sqlite")
        db = connect(path)
        db.execute("CREATE TABLE workflow(id INTEGER PRIMARY KEY,epoch INTEGER,active INTEGER,"
                   "revision INTEGER,code INTEGER,schema INTEGER,phase INTEGER,receipt TEXT)")
        db.execute("INSERT INTO workflow VALUES(1,1,1,7,1,1,3,'stable-op-42')")
        original = row(db)
        for boundary, status in (("before_commit", 71), ("after_commit", 72)):
            result = subprocess.run([sys.executable, __file__, "--worker", path, boundary],
                                    check=False, timeout=15)
            require(result.returncode == status, ("unexpected child exit", result.returncode))
            expected = original if boundary == "before_commit" else (1, 1, 8, 2, 2, 3, "stable-op-42")
            require(row(db) == expected, (boundary, row(db)))
        require(migrate(db, (1, 7, 1)) == 0, "duplicate old migration")
        db.execute("ROLLBACK")
        require(row(db) == (1, 1, 8, 2, 2, 3, "stable-op-42"), "duplicate changed state")
        for phase, epoch, revision, active, ticket in (
                (1, 1, 7, 1, (1, 7, 1)),  # unknown outcome
                (2, 1, 7, 1, (1, 7, 1)),  # receipt not checkpointed
                (3, 2, 7, 1, (1, 7, 1)),  # stale activation
                (3, 1, 8, 1, (1, 7, 1)),  # stale revision
                (3, 1, 7, 0, (1, 7, 1)),  # inactive
                (3, 1, 9223372036854775807, 1, (1, 9223372036854775807, 1))):
            db.execute("UPDATE workflow SET code=1,schema=1,phase=?,epoch=?,revision=?,active=?",
                       (phase, epoch, revision, active))
            old = row(db)
            require(migrate(db, ticket) == 0, ("unexpected admission", old))
            db.execute("COMMIT")
            require(row(db) == old, "rejection mutated state")
        # Two independently opened connections present the same ticket.
        db.execute("UPDATE workflow SET code=1,schema=1,phase=3,epoch=1,revision=7,active=1")
        other = connect(path)
        require(migrate(db, (1, 7, 1)) == 1, "first writer")
        db.execute("COMMIT")
        require(migrate(other, (1, 7, 1)) == 0, "second writer reused ticket")
        other.execute("COMMIT")
        require(row(other) == (1, 1, 8, 2, 2, 3, "stable-op-42"), "receipt changed")
        other.close()
        db.close()
    return {"process_exit_boundaries": 2, "rejection_cases": 7, "two_connection_cas": "passed"}


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--worker":
        worker(sys.argv[2], sys.argv[3])
    else:
        require(len(sys.argv) == 1, "unexpected argument")
        print(json.dumps({"evidence": "REFERENCE_ONLY", "model": explore(),
                          "sqlite": storage_test()}, indent=2, sort_keys=True))
