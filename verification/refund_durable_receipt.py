#!/usr/bin/env python3
"""Transactional refund receipt reference, not a production allocator.
The authoritative charge and receipt share one SQLite transaction. A caller
must not infer success from a timeout. No physical reclamation or remote
side-effect exactly-once guarantee; trusted store and authenticated IDs assumed.
"""
import concurrent.futures
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

def require(ok,msg):
    if not ok:
        raise RuntimeError(msg)

def provision(path):
    fd=os.open(path,os.O_CREAT|os.O_EXCL|os.O_WRONLY,0o600)
    os.close(fd)
    with sqlite3.connect(path) as c:
        c.execute("PRAGMA synchronous=FULL")
        c.execute("CREATE TABLE ledger (singleton INTEGER PRIMARY KEY CHECK(singleton=1), charge INTEGER NOT NULL CHECK(charge>=0))")
        c.execute("INSERT INTO ledger VALUES(1,30)")
        c.execute("CREATE TABLE ticket (id INTEGER PRIMARY KEY, owner INTEGER NOT NULL, amount INTEGER NOT NULL CHECK(amount>0), refunded INTEGER NOT NULL DEFAULT 0 CHECK(refunded IN (0,1)))")
        c.executemany("INSERT INTO ticket(id,owner,amount) VALUES(?,?,?)",[(1,7,10),(2,8,20)])

def connect(path):
    c=sqlite3.connect(Path(path).resolve().as_uri()+"?mode=rw",uri=True,isolation_level=None,timeout=15)
    c.execute("PRAGMA synchronous=FULL")
    require(c.execute("PRAGMA journal_mode").fetchone()==("delete",),"journal mode")
    return c

def refund(path,ticket,owner,amount,mode):
    c=connect(path)
    try:
        c.execute("BEGIN IMMEDIATE")
        row=c.execute("SELECT owner,amount,refunded FROM ticket WHERE id=?",(ticket,)).fetchone()
        if row is None or row[:2]!=(owner,amount):
            c.execute("ROLLBACK")
            return "DENIED"
        if row[2]:
            c.execute("COMMIT")
            return "RECEIPT"
        require(c.execute("UPDATE ledger SET charge=charge-? WHERE singleton=1 AND charge>=?",(amount,amount)).rowcount==1,"underflow")
        require(c.execute("UPDATE ticket SET refunded=1 WHERE id=? AND refunded=0",(ticket,)).rowcount==1,"receipt race")
        if mode=="before":
            os._exit(71)
        c.execute("COMMIT")
        if mode=="after":
            os._exit(72)
        return "RECEIPT"
    finally:
        c.close()

def state(path):
    c=connect(path)
    try:
        c.execute("BEGIN")
        return c.execute("SELECT charge FROM ledger").fetchone()[0],c.execute("SELECT id,refunded FROM ticket ORDER BY id").fetchall()
    finally:
        c.close()

def launch(path,ticket=1,owner=7,amount=10,mode="normal"):
    return subprocess.run([sys.executable,__file__,"--child",str(path),str(ticket),str(owner),str(amount),mode],capture_output=True,text=True,timeout=30)

def check(path,code,out,**kwargs):
    r=launch(path,**kwargs)
    require(r.returncode==code and r.stdout.strip()==out,(r.returncode,r.stdout,r.stderr))

def main():
    with tempfile.TemporaryDirectory() as root:
        p=Path(root)/"ledger.db"
        provision(p)
        check(p,71,"",mode="before")
        require(state(p)==(30,[(1,0),(2,0)]),"precommit failure lost debt")
        check(p,72,"",mode="after")
        require(state(p)==(20,[(1,1),(2,0)]),"postcommit receipt lost")
        check(p,0,"DENIED",owner=8)
        check(p,0,"DENIED",amount=20)
        check(p,0,"DENIED",ticket=9)
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            rs=list(pool.map(lambda _:launch(p),range(16)))
        require(all(r.returncode==0 and r.stdout.strip()=="RECEIPT" for r in rs),"duplicate retry denied")
        require(state(p)==(20,[(1,1),(2,0)]),"duplicate consumed sibling")
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            rs=list(pool.map(lambda _:launch(p,2,8,20),range(16)))
        require(all(r.returncode==0 and r.stdout.strip()=="RECEIPT" for r in rs),"concurrent first refund failed")
        require(state(p)==(0,[(1,1),(2,1)]),"concurrent refund not exactly once")
        # Actual split-transaction mutant: commit debit without its receipt.
        q=Path(root)/"mutant.db"
        provision(q)
        c=connect(q)
        try:
            c.execute("BEGIN IMMEDIATE")
            c.execute("UPDATE ledger SET charge=charge-10")
            c.execute("COMMIT")
        finally:
            c.close()
        check(q,0,"RECEIPT")
        require(state(q)==(10,[(1,1),(2,0)]),"split-commit mutant not exposed")
    print("PASS refund receipt: pre/post commit process exits; 32 concurrent retries; wrong identity denied; split-commit mutant detected")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--child":
        print(refund(sys.argv[2],*map(int,sys.argv[3:6]),sys.argv[6]),flush=True)
    else:
        main()
