#!/usr/bin/env python3
"""Executable SQLite reference for durable-before-publish issuer reservations.

One trusted local DB, explicit provisioning, no rollback or external edits.
Process crashes, not power failures; not a production Atto allocator.
"""
import concurrent.futures
import os
import select
import signal
import shutil
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

SCHEMA = """CREATE TABLE issuer (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    frontier INTEGER NOT NULL CHECK(typeof(frontier)='integer' AND frontier>=0),
    cap INTEGER NOT NULL CHECK(typeof(cap)='integer' AND cap>0),
    CHECK(frontier<=cap)
)"""

def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)

def provision(path, cap):
    require(type(cap) is int and 0 < cap <= 2**63-1, "invalid cap")
    # Exclusive creation; never silently reset a missing/corrupt existing store.
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.close(fd)
    with sqlite3.connect(path) as c:
        c.execute("PRAGMA synchronous=FULL")
        c.execute(SCHEMA)
        c.execute("INSERT INTO issuer VALUES(1,0,?)", (cap,))

def open_existing(path):
    c = sqlite3.connect(Path(path).resolve().as_uri()+"?mode=rw",
                        uri=True, isolation_level=None, timeout=15)
    try:
        c.execute("PRAGMA synchronous=FULL")
        require(c.execute("PRAGMA synchronous").fetchone() == (2,), "sync mode")
        require(c.execute("PRAGMA journal_mode").fetchone() == ("delete",), "journal mode")
        require(c.execute("SELECT sql FROM sqlite_master WHERE type='table' AND name='issuer'").fetchone() == (SCHEMA,), "schema mismatch")
        return c
    except BaseException:
        c.close()
        raise

def reserve(path, crash="none"):
    c = open_existing(path)
    try:
        c.execute("BEGIN IMMEDIATE")
        rows = c.execute("SELECT singleton,frontier,cap FROM issuer").fetchall()
        require(len(rows)==1, "invalid inventory")
        key, old, cap = rows[0]
        require(key==1 and type(old) is int and type(cap) is int and 0<=old<=cap and cap>0, "invalid state")
        if old==cap:
            c.execute("ROLLBACK")
            return None
        new = old+1
        require(c.execute("UPDATE issuer SET frontier=? WHERE singleton=1 AND frontier=?", (new,old)).rowcount==1, "lost update")
        if crash=="pause_before_commit":
            pause_for_kill()
        if crash=="before_commit":
            os._exit(71)
        c.execute("COMMIT")
        if crash=="pause_after_commit":
            pause_for_kill()
        if crash=="after_commit":
            os._exit(72)
        return new
    finally:
        c.close()

def frontier(path):
    c = open_existing(path)
    try:
        return c.execute("SELECT frontier FROM issuer").fetchone()[0]
    finally:
        c.close()

def pause_for_kill():
    print("READY", flush=True)
    # The parent sends SIGKILL, never a cooperative exit.
    while True:
        signal.pause()

def kill_at(path, mode):
    proc = subprocess.Popen([sys.executable, __file__, "--child", str(path), mode],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        ready, _, _ = select.select([proc.stdout], [], [], 15)
        require(bool(ready), ("child readiness timeout", mode))
        require(proc.stdout.readline() == b"READY\n", ("wrong barrier", mode))
        proc.kill()
        out, err = proc.communicate(timeout=15)
        require(proc.returncode == -signal.SIGKILL and not out and not err,
                (mode, proc.returncode, out, err))
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=15)

def exhaustion_race(path):
    # Start multiple independent processes against the last available ID.
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(lambda _: launch(path), range(16)))
    require(all(r.returncode == 0 for r in results),
            [(r.returncode, r.stderr) for r in results])
    outputs = [r.stdout.strip() for r in results]
    require(outputs.count(str(2**63-1)) == 1 and outputs.count("EXHAUSTED") == 15,
            ("last ID race", outputs))
    require(frontier(path) == 2**63-1, "last ID race wrapped")

def child(path, mode):
    n = reserve(path, mode)
    print("EXHAUSTED" if n is None else n, flush=True)

def launch(path, mode="none"):
    return subprocess.run([sys.executable, __file__, "--child", str(path), mode],
                          capture_output=True, text=True, timeout=30)

def check_child(path, mode, status, output):
    r = launch(path, mode)
    require(r.returncode==status and r.stdout.strip()==output,
            (mode,r.returncode,r.stdout,r.stderr))

def main():
    with tempfile.TemporaryDirectory() as root:
        p = Path(root)/"issuer.db"
        provision(p, 45)
        check_child(p,"before_commit",71,"")
        require(frontier(p)==0,"uncommitted reservation survived")
        check_child(p,"none",0,"1")
        check_child(p,"after_commit",72,"")
        require(frontier(p)==2,"durable reservation was lost")
        check_child(p,"none",0,"3")
        # 40 independently opened processes; no shared Python lock.
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(lambda _: launch(p), range(40)))
        require(all(r.returncode==0 for r in results),[(r.returncode,r.stderr) for r in results])
        ids = sorted(int(r.stdout.strip()) for r in results)
        require(ids==list(range(4,44)),("concurrent uniqueness",ids))
        check_child(p,"after_commit",72,"")
        require(frontier(p)==44,"last burned reservation lost")
        check_child(p,"none",0,"45")
        for _ in range(3):
            check_child(p,"none",0,"EXHAUSTED")
        require(frontier(p)==45,"exhaustion mutated frontier")
        try:
            provision(p,45)
        except FileExistsError:
            pass
        else:
            raise RuntimeError("reprovision overwrote history")
        require(frontier(p)==45,"reprovision modified DB")
        missing=Path(root)/"missing.db"
        require(launch(missing).returncode!=0 and not missing.exists(),"missing store created")
        bad=Path(root)/"bad.db"
        bad.write_bytes(b"corrupt")
        require(launch(bad).returncode!=0 and bad.read_bytes()==b"corrupt","corrupt store overwritten")
        # Actual signed SQLite INTEGER boundary; reserve the last value.
        wide=Path(root)/"wide.db"
        provision(wide,2**63-1)
        with sqlite3.connect(wide) as c:
            c.execute("UPDATE issuer SET frontier=?", (2**63-2,))
        check_child(wide,"none",0,str(2**63-1))
        check_child(wide,"none",0,"EXHAUSTED")
        require(frontier(wide)==2**63-1,"signed boundary wrapped")
        # Forced termination with a real signal at observed transaction barriers.
        killed=Path(root)/"killed.db"
        provision(killed,4)
        kill_at(killed,"pause_before_commit")
        require(frontier(killed)==0,"SIGKILL before commit survived")
        check_child(killed,"none",0,"1")
        kill_at(killed,"pause_after_commit")
        require(frontier(killed)==2,"SIGKILL after commit lost durable ID")
        check_child(killed,"none",0,"3")
        # Check last available ID under competing writers at signed maximum.
        race=Path(root)/"race.db"
        provision(race,2**63-1)
        with sqlite3.connect(race) as c:
            c.execute("UPDATE issuer SET frontier=?", (2**63-2,))
        exhaustion_race(race)
        # Explicit negative control: a valid older database snapshot cannot
        # be detected using only the restored local state. A trusted external
        # monotonic anchor or distinct namespace is required.
        restored=Path(root)/"restored.db"
        backup=Path(root)/"backup.db"
        provision(restored,5)
        check_child(restored,"none",0,"1")
        shutil.copyfile(restored,backup)
        check_child(restored,"none",0,"2")
        shutil.copyfile(backup,restored)
        check_child(restored,"none",0,"2")
        # Negative control: intentionally publish before committing. A crash
        # loses the transaction, so the next real reserve reissues exposed ID.
        mutant=Path(root)/"mutant.db"
        provision(mutant,3)
        r=subprocess.run([sys.executable,__file__,"--mutant",str(mutant)],
                         capture_output=True,text=True,timeout=30)
        require(r.returncode==73 and r.stdout.strip()=="1","mutant did not expose ID")
        check_child(mutant,"none",0,"1")
    print("PASS sqlite",sqlite3.sqlite_version,"40 concurrent reservations; rollback, burn, exhaustion, reopen, missing/corrupt, i64 boundary, premature-publication mutant; SIGKILL before/after commit; 16 final-ID contenders; restored snapshot replay detected as negative control")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--child":
        child(sys.argv[2],sys.argv[3])
    elif len(sys.argv)>1 and sys.argv[1]=="--mutant":
        c=open_existing(sys.argv[2])
        c.execute("BEGIN IMMEDIATE")
        c.execute("UPDATE issuer SET frontier=1 WHERE singleton=1")
        print(1,flush=True)
        os._exit(73)
    else:
        main()
