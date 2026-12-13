#!/usr/bin/env python3
"""Authenticated issuer response reference; symmetric trust, not a network service.

HMAC-SHA-256 authenticates fixed-width canonical context. A verifier holding
the shared key can forge messages, so this is not asymmetric authority proof.
Keys are ephemeral test keys, never production credentials.
"""
import hmac
import secrets
import struct
from issuer_sqlite_crash_recovery import require

DOMAIN=b"atto.issuer.v1\x00"
FRAME=struct.Struct(">BQQQQQ")
MAX=2**63-1
REQUEST=1
RESPONSE=2

def encode(kind, epoch, authority, session, attempt, issuer):
    require(type(kind) is int and kind in (REQUEST,RESPONSE),"kind")
    require(all(type(x) is int and 0<x<=MAX for x in (epoch,authority,session,attempt)),"context")
    require(type(issuer) is int and ((kind==REQUEST and issuer==0) or
            (kind==RESPONSE and 0<issuer<=MAX)),"issuer")
    return DOMAIN+FRAME.pack(kind,epoch,authority,session,attempt,issuer)

def sign(key,*fields):
    body=encode(*fields)
    return body+hmac.digest(key,body,"sha256")

def decode(key,wire):
    if type(wire) is not bytes or len(wire)!=len(DOMAIN)+FRAME.size+32:
        return None
    body,tag=wire[:-32],wire[-32:]
    if not hmac.compare_digest(hmac.digest(key,body,"sha256"),tag):
        return None
    if not body.startswith(DOMAIN):
        return None
    fields=FRAME.unpack(body[len(DOMAIN):])
    try:
        if encode(*fields)!=body:
            return None
    except RuntimeError:
        return None
    return fields

class Receiver:
    def __init__(self,key,epoch,authority,session,attempt):
        self.key=key
        self.context=(epoch,authority,session,attempt)
        self.pending=True
        self.last=0
    def receive(self,wire):
        fields=decode(self.key,wire)
        if fields is None or not self.pending:
            return False
        kind,*rest=fields
        if kind!=RESPONSE or tuple(rest[:4])!=self.context or rest[4]<=self.last:
            return False
        self.last=rest[4]
        self.pending=False
        return True

def main():
    # Published HMAC-SHA-256 RFC 4231 test case 1.
    require(hmac.digest(bytes([11])*20,b"Hi There","sha256").hex()==
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            "HMAC known-answer failure")
    key=secrets.token_bytes(32)
    other=secrets.token_bytes(32)
    fields=(RESPONSE,2,7,11,3,29)
    valid=sign(key,*fields)
    receiver=Receiver(key,2,7,11,3)
    def reject(wire):
        before=(receiver.pending,receiver.last)
        require(not receiver.receive(wire),"invalid response accepted")
        require((receiver.pending,receiver.last)==before,"rejection mutated state")
    # Every individual bit of body and authentication tag.
    for i in range(len(valid)):
        for bit in range(8):
            corrupt=bytearray(valid)
            corrupt[i]^=1<<bit
            reject(bytes(corrupt))
    for n in range(len(valid)):
        reject(valid[:n])
    reject(valid+b"\x00")
    reject(sign(other,*fields))
    # Genuine MACs under wrong protocol context are still denied.
    for index,value in [(1,1),(2,8),(3,12),(4,4)]:
        wrong=list(fields); wrong[index]=value
        reject(sign(key,*wrong))
    reject(sign(key,REQUEST,2,7,11,3,0))
    wrong_domain=b"evil"+valid[4:-32]
    reject(wrong_domain+hmac.digest(key,wrong_domain,"sha256"))
    malformed=DOMAIN+FRAME.pack(RESPONSE,2,7,11,3,0)
    reject(malformed+hmac.digest(key,malformed,"sha256"))
    require(receiver.receive(valid),"valid response denied")
    reject(valid)
    # Actual mutation: parse unverified body and accept matching context.
    forged=valid[:-32]+bytes(32)
    def missing_mac(wire):
        return FRAME.unpack(wire[len(DOMAIN):-32])==fields
    require(not Receiver(key,2,7,11,3).receive(forged) and missing_mac(forged),
            "missing MAC mutant not exposed")
    # Actual mutation: omit session check while retaining real MAC.
    peer=sign(key,RESPONSE,2,7,12,3,29)
    class MissingSession(Receiver):
        def receive(self,wire):
            fields=decode(self.key,wire)
            if fields is None or not self.pending:
                return False
            kind,epoch,authority,session,attempt,value=fields
            if kind!=RESPONSE or (epoch,authority,attempt)!=(self.context[0],self.context[1],self.context[3]) or value<=self.last:
                return False
            self.last=value
            self.pending=False
            return True
    ref=Receiver(key,2,7,11,3)
    mutant=MissingSession(key,2,7,11,3)
    require(not ref.receive(peer) and ref.pending and ref.last==0,"peer accepted")
    require(mutant.receive(peer) and not mutant.pending and mutant.last==29,
            "missing session mutant not exposed")
    print("PASS authenticated envelope:",len(valid)*8,"bit mutations;",
          len(valid),"truncations; wrong key/context/direction; replay; mutation controls")

if __name__=="__main__":
    main()
