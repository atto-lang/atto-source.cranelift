#!/usr/bin/env python3
"""Trusted external authority reference, NOT rollback-proof storage.
Restore only the local file; the separate authority must remain trusted,
nonrollbackable and exclusively provisioned. No local state authorizes IDs.
"""
import concurrent.futures
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from issuer_sqlite_crash_recovery import provision, reserve, require, frontier

def issue(anchor, local):
    # Open local existing state before consuming an ID; never create on failure.
    c = sqlite3.connect(Path(local).resolve().as_uri()+"?mode=rw",
                        uri=True, isolation_level=None, timeout=15)
    try:
        c.execute("PRAGMA synchronous=FULL")
        c.execute("BEGIN IMMEDIATE")
        rows=c.execute("SELECT last_id FROM local").fetchall()
        require(len(rows)==1 and type(rows[0][0]) is int and rows[0][0]>=0,
                "invalid local inventory")
        # Anchor commit precedes local commit and publication.
        n=reserve(anchor)
        if n is None:
            c.execute("ROLLBACK")
            return None
        require(n>rows[0][0], "local state ahead of authority")
        require(c.execute("UPDATE local SET last_id=?", (n,)).rowcount==1,
                "invalid local inventory")
        c.execute("COMMIT")
        return n
    finally:
        c.close()

def launch(anchor,local):
    return subprocess.run([sys.executable,__file__,"--child",str(anchor),str(local)],
                          text=True,capture_output=True,timeout=30)

def local_init(path):
    with sqlite3.connect(path) as c:
        c.execute("CREATE TABLE local(last_id INTEGER NOT NULL CHECK(last_id>=0))")
        c.execute("INSERT INTO local VALUES(0)")

def check(anchor,local,expected):
    r=launch(anchor,local)
    require(r.returncode==0 and r.stdout.strip()==str(expected),
            (r.returncode,r.stdout,r.stderr))

def main():
    with tempfile.TemporaryDirectory() as root:
        a=Path(root)/"anchor.db"
        l=Path(root)/"local.db"
        b=Path(root)/"local-backup.db"
        provision(a,25)
        local_init(l)
        check(a,l,1)
        shutil.copyfile(l,b)
        check(a,l,2)
        shutil.copyfile(b,l)
        check(a,l,3)
        require(frontier(a)==3,"restore changed anchor")
        # Independently opened child processes with shared authority.
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            rs=list(pool.map(lambda _: launch(a,l),range(20)))
        require(all(r.returncode==0 for r in rs),[(r.returncode,r.stderr) for r in rs])
        require(sorted(int(r.stdout) for r in rs)==list(range(4,24)),"duplicate/missing identity")
        # Burn an ID without touching local state (post-anchor-commit interruption).
        require(reserve(a)==24,"burn failed")
        check(a,l,25)
        shutil.copyfile(b,l)
        check(a,l,"EXHAUSTED")
        require(frontier(a)==25,"exhaustion changed anchor")
        missing=Path(root)/"missing.db"
        before=l.read_bytes()
        require(launch(missing,l).returncode!=0 and not missing.exists(),"anchor recreated")
        require(l.read_bytes()==before,"failed anchor changed local")
        # Demonstrate the limit: restoration of both stores revives IDs.
        x=Path(root)/"mutant-anchor.db"
        y=Path(root)/"mutant-local.db"
        provision(x,3)
        local_init(y)
        check(x,y,1)
        xb=Path(root)/"anchor-backup.db"
        yb=Path(root)/"mutant-local-backup.db"
        shutil.copyfile(x,xb); shutil.copyfile(y,yb)
        check(x,y,2)
        shutil.copyfile(xb,x); shutil.copyfile(yb,y)
        check(x,y,2)
    print("PASS external anchor: local restore fenced; 20 concurrent unique IDs; burned ID; exhaustion; missing authority denied; dual restore negative control")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--child":
        n=issue(sys.argv[2],sys.argv[3])
        print("EXHAUSTED" if n is None else n,flush=True)
    else:
        main()
