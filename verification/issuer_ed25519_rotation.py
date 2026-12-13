#!/usr/bin/env python3
"""Ed25519 public-key-only verifier with a durable, serialized epoch fence.

Trusted offline provisioning/rotation, one fixed client session, trusted
nonrollbackable SQLite store. Reference only, not a network or PKI service.
"""
from pathlib import Path
import os
import sqlite3
import struct
import tempfile
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
from issuer_sqlite_crash_recovery import require

DOMAIN=b"atto.issuer.ed25519.v1\x00"
FRAME=struct.Struct(">BQQQQQ")
MAX=2**63-1

def pub(key):
    return key.public_key().public_bytes(Encoding.Raw,PublicFormat.Raw)

def frame(epoch,authority,session,attempt,issuer):
    require(all(type(x) is int and 0<x<=MAX for x in (epoch,authority,session,attempt,issuer)),"invalid field")
    return DOMAIN+FRAME.pack(2,epoch,authority,session,attempt,issuer)

def sign(key,*fields):
    body=frame(*fields)
    return body+key.sign(body)

def parse(key,wire):
    if type(wire) is not bytes or len(wire)!=len(DOMAIN)+FRAME.size+64:
        return None
    body,sig=wire[:-64],wire[-64:]
    if not body.startswith(DOMAIN):
        return None
    try:
        Ed25519PublicKey.from_public_bytes(key).verify(sig,body)
        kind,*fields=FRAME.unpack(body[len(DOMAIN):])
        if kind!=2 or frame(*fields)!=body:
            return None
        return fields
    except (InvalidSignature,ValueError,RuntimeError):
        return None

SCHEMA="""CREATE TABLE verifier (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 epoch INTEGER NOT NULL CHECK(epoch>0),
 public BLOB NOT NULL CHECK(length(public)=32),
 attempt INTEGER NOT NULL CHECK(attempt>=0),
 pending INTEGER NOT NULL CHECK(pending IN (0,1)),
 last INTEGER NOT NULL CHECK(last>=0),
 authority INTEGER NOT NULL CHECK(authority>0),
 session INTEGER NOT NULL CHECK(session>0),
 CHECK(pending=0 OR attempt>0)
)"""

def provision(path,key):
    fd=os.open(path,os.O_CREAT|os.O_EXCL|os.O_WRONLY,0o600)
    os.close(fd)
    with sqlite3.connect(path) as c:
        c.execute("PRAGMA synchronous=FULL")
        c.execute(SCHEMA)
        c.execute("CREATE TABLE retired_keys(public BLOB PRIMARY KEY CHECK(length(public)=32))")
        c.execute("INSERT INTO verifier VALUES(1,1,?,0,0,0,7,11)",(key,))

def transact(path,op,*args):
    c=sqlite3.connect(Path(path).resolve().as_uri()+"?mode=rw",uri=True,
                      isolation_level=None,timeout=15)
    try:
        c.execute("PRAGMA synchronous=FULL")
        require(c.execute("PRAGMA journal_mode").fetchone()==("delete",),"journal mode")
        require(c.execute("PRAGMA synchronous").fetchone()==(2,),"sync mode")
        c.execute("BEGIN IMMEDIATE")
        rows=c.execute("SELECT epoch,public,attempt,pending,last,authority,session FROM verifier").fetchall()
        require(len(rows)==1,"inventory")
        e,k,q,p,l,a,s=rows[0]
        require(all(type(x) is int for x in (e,q,p,l,a,s)) and
                0<e<=MAX and 0<=q<=MAX and p in (0,1) and 0<=l<=MAX and
                0<a<=MAX and 0<s<=MAX and (not p or q>0) and
                type(k) is bytes and len(k)==32,"invalid durable state")
        result=False
        if op=="state":
            result=rows[0]
        elif op=="begin":
            if not p and q<MAX:
                c.execute("UPDATE verifier SET attempt=?,pending=1",(q+1,))
                result=q+1
        elif op=="rotate":
            # This entrypoint is trusted administration, not a remote command.
            new_epoch,new_key=args
            if type(new_epoch) is int and new_epoch==e+1 and new_epoch<=MAX and type(new_key) is bytes and len(new_key)==32 and new_key!=k and c.execute("SELECT 1 FROM retired_keys WHERE public=?",(new_key,)).fetchone() is None:
                Ed25519PublicKey.from_public_bytes(new_key)
                c.execute("INSERT INTO retired_keys VALUES(?)",(k,))
                c.execute("UPDATE verifier SET epoch=?,public=?,pending=0",(new_epoch,new_key))
                result=True
        elif op=="receive":
            fields=parse(k,args[0])
            if fields is not None and p and tuple(fields[:4])==(e,a,s,q) and fields[4]>l:
                c.execute("UPDATE verifier SET pending=0,last=?",(fields[4],))
                result=True
        else:
            raise RuntimeError("unknown operation")
        c.execute("COMMIT")
        return result
    finally:
        c.close()

def main():
    # RFC 8032 Ed25519 test vector 1: empty message.
    seed=bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
    expected_pub=bytes.fromhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
    expected_sig=bytes.fromhex("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"+"5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b")
    known=Ed25519PrivateKey.from_private_bytes(seed)
    require(pub(known)==expected_pub and known.sign(b"")==expected_sig,"known answer")
    Ed25519PublicKey.from_public_bytes(expected_pub).verify(expected_sig,b"")
    with tempfile.TemporaryDirectory() as root:
        path=Path(root)/"verifier.db"
        old=Ed25519PrivateKey.generate()
        new=Ed25519PrivateKey.generate()
        provision(path,pub(old))
        require(transact(path,"begin")==1,"begin")
        wire=sign(old,1,7,11,1,10)
        def reject(msg):
            before=transact(path,"state")
            require(transact(path,"receive",msg) is False,"invalid accepted")
            require(transact(path,"state")==before,"denial mutated state")
        for i in range(len(wire)):
            for bit in range(8):
                bad=bytearray(wire); bad[i]^=1<<bit
                reject(bytes(bad))
        for n in range(len(wire)):
            reject(wire[:n])
        reject(wire+b"\0")
        reject(sign(new,1,7,11,1,10))
        for fields in [(1,8,11,1,10),(1,7,12,1,10),(1,7,11,2,10)]:
            reject(sign(old,*fields))
        require(transact(path,"receive",wire) is True,"valid denied")
        reject(wire)
        require(transact(path,"begin")==2,"begin old pending")
        delayed=sign(old,1,7,11,2,11)
        before=transact(path,"state")
        require(not transact(path,"rotate",1,pub(new)) and not transact(path,"rotate",3,pub(new)) and not transact(path,"rotate",2,pub(old)),"bad rotation")
        require(transact(path,"state")==before,"bad rotation mutated")
        require(transact(path,"rotate",2,pub(new)),"rotate")
        reject(delayed)
        rotated=transact(path,"state")
        require(not transact(path,"rotate",3,pub(old)),"retired key reused")
        require(transact(path,"state")==rotated,"retired key denial mutated state")
        require(transact(path,"begin")==3,"begin new epoch")
        reject(sign(old,2,7,11,3,12))
        reject(sign(new,1,7,11,3,12))
        reject(sign(new,2,7,11,3,10))
        fresh=sign(new,2,7,11,3,12)
        require(transact(path,"receive",fresh) is True,"new key denied")
        reject(fresh)
        require(transact(path,"state")[:5]==(2,pub(new),3,0,12),"persistent state")
        # Actual signed maximum epoch, no rotation wrap.
        with sqlite3.connect(path) as c:
            c.execute("UPDATE verifier SET epoch=?",(MAX,))
        require(not transact(path,"rotate",MAX+1,pub(old)),"epoch wrap")
        require(transact(path,"begin")==4,"final epoch begin")
        require(transact(path,"receive",sign(new,MAX,7,11,4,13)) is True,"final epoch response")
        # Negative control: if verifier ignores signature, body is still plausible.
        forged=fresh[:-64]+bytes(64)
        require(parse(pub(new),forged) is None and FRAME.unpack(forged[len(DOMAIN):-64])==(2,2,7,11,3,12),"signature mutant")
    print("PASS Ed25519 rotation:",len(wire)*8,"bit mutations;",len(wire),"truncations; old key, stale epoch, replay, persistent cancellation, final epoch")

if __name__=="__main__":
    main()
