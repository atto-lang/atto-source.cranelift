#!/usr/bin/env python3
"""Root-authorized rotation certificate reference.
Pinned root public key is supplied by trusted configuration, not by a message.
The issuer response key cannot authorize its own replacement. Candidate key
proves possession. SQLite serializes rotation and response admission.
No root rotation, root compromise, rollback-resistant hardware or PKI claim.
"""
import concurrent.futures
import os
from pathlib import Path
import sqlite3
import struct
import subprocess
import sys
import tempfile
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from issuer_ed25519_rotation import provision, transact, pub, sign, MAX
from issuer_sqlite_crash_recovery import require

DOMAIN=b"atto.issuer.rotation.v1\x00"
POP=b"atto.issuer.rotation.possession.v1\x00"
FIELDS=struct.Struct(">QQQ32s32s")

def certificate(root, candidate, authority, epoch, current):
    body=DOMAIN+FIELDS.pack(authority,epoch,epoch+1,current,pub(candidate))
    return body+root.sign(body)+candidate.sign(POP+body)

def verified(root_public, wire):
    if type(wire) is not bytes or len(wire)!=len(DOMAIN)+FIELDS.size+128:
        return None
    body,root_sig,pop_sig=wire[:-128],wire[-128:-64],wire[-64:]
    if not body.startswith(DOMAIN):
        return None
    try:
        Ed25519PublicKey.from_public_bytes(root_public).verify(root_sig,body)
        a,e,n,k,nk=FIELDS.unpack(body[len(DOMAIN):])
        if not (0<a<=MAX and 0<e<n<=MAX and n==e+1 and k!=nk):
            return None
        Ed25519PublicKey.from_public_bytes(nk).verify(pop_sig,POP+body)
        return a,e,n,k,nk
    except (InvalidSignature,ValueError):
        return None

def apply(path,root_public,wire,crash="none"):
    fields=verified(root_public,wire)
    if fields is None:
        return False
    a,e,n,k,nk=fields
    # Never create/reset a missing store. Compare state inside writer lock.
    c=sqlite3.connect(Path(path).resolve().as_uri()+"?mode=rw",uri=True,
                      isolation_level=None,timeout=15)
    try:
        c.execute("PRAGMA synchronous=FULL")
        require(c.execute("PRAGMA synchronous").fetchone()==(2,),"sync mode")
        require(c.execute("PRAGMA journal_mode").fetchone()==("delete",),"journal mode")
        c.execute("BEGIN IMMEDIATE")
        rows=c.execute("SELECT singleton,authority,epoch,public FROM verifier").fetchall()
        require(len(rows)==1 and rows[0][0]==1,"invalid state")
        if rows[0]!=(1,a,e,k) or c.execute("SELECT 1 FROM retired_keys WHERE public=?",(nk,)).fetchone() is not None:
            c.execute("ROLLBACK")
            return False
        require(c.execute("INSERT INTO retired_keys VALUES(?)",(k,)).rowcount==1,"retirement")
        require(c.execute("UPDATE verifier SET epoch=?,public=?,pending=0 WHERE singleton=1 AND epoch=? AND public=?",(n,nk,e,k)).rowcount==1,"lost rotation")
        if crash=="before":
            os._exit(71)
        c.execute("COMMIT")
        if crash=="after":
            os._exit(72)
        return True
    finally:
        c.close()

def launch(path,root_public,wire,mode="none"):
    return subprocess.run([sys.executable,__file__,"--apply",str(path),
                           root_public.hex(),wire.hex(),mode],capture_output=True,
                          text=True,timeout=30)

def main():
    root=Ed25519PrivateKey.generate()
    wrong=Ed25519PrivateKey.generate()
    old=Ed25519PrivateKey.generate()
    new=Ed25519PrivateKey.generate()
    rp=pub(root)
    with tempfile.TemporaryDirectory() as tmp:
        path=Path(tmp)/"verifier.db"
        provision(path,pub(old))
        require(transact(path,"begin")==1,"begin")
        cert=certificate(root,new,7,1,pub(old))
        def reject(wire):
            before=transact(path,"state")
            require(not apply(path,rp,wire),"invalid certificate accepted")
            require(transact(path,"state")==before,"rejection mutated state")
        for i in range(len(cert)):
            for bit in range(8):
                bad=bytearray(cert); bad[i]^=1<<bit
                reject(bytes(bad))
        reject(certificate(wrong,new,7,1,pub(old)))
        reject(certificate(old,new,7,1,pub(old)))
        reject(certificate(root,new,8,1,pub(old)))
        reject(certificate(root,new,7,2,pub(old)))
        reject(certificate(root,new,7,1,pub(wrong)))
        reject(cert[:-1]); reject(cert+b"\0")
        # Root-signed body with possession signature from another key.
        reject(cert[:-64]+wrong.sign(POP+cert[:-128]))
        before=transact(path,"state")
        r=launch(path,rp,cert,"before")
        require(r.returncode==71 and not r.stdout,"precommit crash")
        require(transact(path,"state")==before,"precommit changed verifier")
        with sqlite3.connect(path) as c:
            require(c.execute("SELECT count(*) FROM retired_keys").fetchone()==(0,),"precommit retired key")
        r=launch(path,rp,cert,"after")
        require(r.returncode==72 and not r.stdout,"postcommit crash")
        require(transact(path,"state")[:5]==(2,pub(new),1,0,0),"postcommit lost rotation")
        reject(cert)
        reject(certificate(root,old,7,2,pub(new)))
        # Independent processes all present authorized certificates for
        # the exact same prior state. Exactly one rotation may commit.
        candidates=[Ed25519PrivateKey.generate() for _ in range(8)]
        certs=[certificate(root,x,7,2,pub(new)) for x in candidates]
        require(transact(path,"begin")==2,"second pending")
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            receipts=list(pool.map(lambda w:launch(path,rp,w),certs))
        require(all(x.returncode==0 for x in receipts),[(x.returncode,x.stderr) for x in receipts])
        outputs=[x.stdout.strip() for x in receipts]
        require(outputs.count("True")==1 and outputs.count("False")==7,("rotation race",outputs))
        winner=candidates[outputs.index("True")]
        require(transact(path,"state")[:5]==(3,pub(winner),2,0,0),"race state")
        with sqlite3.connect(path) as c:
            require(c.execute("SELECT public FROM retired_keys").fetchall() and
                    set(x[0] for x in c.execute("SELECT public FROM retired_keys"))=={pub(old),pub(new)},"retired history")
        require(transact(path,"begin")==3,"third pending")
        require(not transact(path,"receive",sign(new,3,7,11,3,9)),"retired signer accepted")
        require(transact(path,"receive",sign(winner,3,7,11,3,9)) is True,"winner denied")
        # Race old response vs next authorized rotation: whichever commits
        # first determines whether old response is admitted, never twice.
        require(transact(path,"begin")==4,"fourth pending")
        successor=Ed25519PrivateKey.generate()
        next_cert=certificate(root,successor,7,3,pub(winner))
        reply=sign(winner,3,7,11,4,10)
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            rr=pool.submit(transact,path,"receive",reply)
            rot=pool.submit(apply,path,rp,next_cert)
            accepted=rr.result()
            require(rot.result() is True,"rotation lost")
        require(transact(path,"state")[:5]==(4,pub(successor),4,0,10 if accepted else 9),"nonlinearizable race")
        require(not transact(path,"receive",reply),"old reply accepted after rotation")
        # Negative control: valid possession alone is not root authorization.
        unauthorized=certificate(wrong,old,7,4,pub(successor))
        require(verified(pub(wrong),unauthorized) is not None and
                verified(rp,unauthorized) is None,"root fence mutation")
    print("PASS root rotation:",len(cert)*8,"bit mutations; pre/post commit crash; 8 competing certificates; response/rotation race; root and possession fences")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--apply":
        print(apply(sys.argv[2],bytes.fromhex(sys.argv[3]),bytes.fromhex(sys.argv[4]),sys.argv[5]),flush=True)
    else:
        main()
