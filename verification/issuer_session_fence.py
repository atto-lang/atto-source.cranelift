#!/usr/bin/env python3
"""Host reference: durable session identity, trusted process-bound responses.

Distinct session and issuer stores must remain outside rollback scope.
No transport authentication or production runtime integration is claimed.
"""
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile
from issuer_sqlite_crash_recovery import provision, reserve, frontier, require
from issuer_lost_response import Client, start, committed, deliver

class SessionClient(Client):
    def __init__(self, session, limit):
        super().__init__(limit)
        self.session = session
    def receive_envelope(self, session, attempt, value):
        if session != self.session:
            return False
        return self.receive(attempt, value)

def worker(store):
    session = reserve(store)
    if session is None:
        print(json.dumps(["EXHAUSTED"]), flush=True)
        return
    client = SessionClient(session, 2)
    print(json.dumps(["READY",session]), flush=True)
    for raw in sys.stdin:
        cmd=json.loads(raw)
        if cmd[0]=="begin":
            answer=client.begin()
        elif cmd[0]=="receive":
            answer=client.receive_envelope(*cmd[1:])
        elif cmd[0]=="timeout":
            client.timeout(cmd[1])
            answer=None
        elif cmd[0]=="state":
            answer=[client.session,client.pending,client.last,client.counter]
        else:
            raise RuntimeError("unknown command")
        print(json.dumps(answer),flush=True)

def read(proc):
    ready,_,_=select.select([proc.stdout],[],[],15)
    require(bool(ready),"client reply timeout")
    raw=proc.stdout.readline()
    require(bool(raw),"client pipe closed")
    return json.loads(raw)

def call(proc, *args):
    proc.stdin.write((json.dumps(args)+"\n").encode())
    proc.stdin.flush()
    return read(proc)

def launch_client(store):
    return subprocess.Popen([sys.executable,__file__,"--client",str(store)],
                            stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)

def envelope(session, handle):
    attempt, value=deliver(handle)
    return [session,attempt,value]

def main():
    with tempfile.TemporaryDirectory() as root:
        sessions=Path(root)/"sessions.db"
        issuers=Path(root)/"issuers.db"
        provision(sessions,3)
        provision(issuers,4)
        clients=[]
        requests=[]
        try:
            a=launch_client(sessions); clients.append(a)
            require(read(a)==["READY",1],"first session")
            require(call(a,"begin")==1,"first attempt")
            old=start(issuers,1); requests.append(old); committed(old)
            # Kill the client after the authority commits but before reply.
            a.kill(); a.communicate(timeout=15)
            require(frontier(sessions)==1 and frontier(issuers)==1,"restart rewound store")
            b=launch_client(sessions); clients.append(b)
            require(read(b)==["READY",2],"peer session")
            require(call(b,"begin")==1,"peer attempt")
            peer=start(issuers,1); requests.append(peer); committed(peer)
            c=launch_client(sessions); clients.append(c)
            require(read(c)==["READY",3],"replacement session")
            require(call(c,"begin")==1,"replacement attempt")
            current=start(issuers,1); requests.append(current); committed(current)
            stale=envelope(1,old)
            other=envelope(2,peer)
            fresh=envelope(3,current)
            require(stale==[1,1,1] and other==[2,1,2] and fresh==[3,1,3],"bad authority receipts")
            require(call(c,"receive",*stale) is False,"old session accepted")
            require(call(c,"receive",*other) is False,"peer session accepted")
            require(call(b,"receive",*fresh) is False,"cross-session response accepted")
            require(call(c,"state")==[3,1,0,1],"stale response mutated replacement")
            require(call(b,"state")==[2,1,0,1],"peer response mutated peer")
            require(call(c,"receive",*fresh) is True,"replacement reply denied")
            require(call(b,"receive",*other) is True,"peer reply denied")
            require(call(c,"receive",*fresh) is False,"duplicate accepted")
            require(call(c,"begin")==2,"second attempt")
            last=start(issuers,2); requests.append(last); committed(last)
            require(call(c,"receive",*fresh) is False,"old attempt accepted")
            require(call(c,"state")==[3,2,3,2],"old attempt mutated state")
            require(call(c,"receive",*envelope(3,last)) is True,"last response denied")
            require(call(c,"begin") is None,"attempt wrapped")
            exhausted=launch_client(sessions); clients.append(exhausted)
            require(read(exhausted)==["EXHAUSTED"],"session wrapped")
            exhausted.communicate(timeout=15)
            require(exhausted.returncode==0 and frontier(sessions)==3,"session exhaustion mutated")
            require(frontier(issuers)==4 and reserve(issuers) is None,"issuer exhaustion")
            # Execute an actual mutant that drops the session comparison.
            class MissingSession(SessionClient):
                def receive_envelope(self, session, attempt, value):
                    return self.receive(attempt,value)
            ref=SessionClient(3,2); mutant=MissingSession(3,2)
            ref.begin(); mutant.begin()
            require(not ref.receive_envelope(*stale) and ref.pending==1,"reference missed fence")
            require(mutant.receive_envelope(*stale) and mutant.pending is None,"mutant not exposed")
        finally:
            for _,proc in requests:
                if proc.poll() is None:
                    proc.kill(); proc.communicate(timeout=15)
            for proc in clients:
                if proc.poll() is None:
                    proc.kill(); proc.communicate(timeout=15)
    print("PASS session fence: actual client restart; simultaneous sessions; cross-session and stale-attempt denial; exhaustion; executed missing-session mutant")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--client":
        worker(sys.argv[2])
    else:
        main()
