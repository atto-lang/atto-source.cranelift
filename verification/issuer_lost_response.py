#!/usr/bin/env python3
"""Real process/pipe reference for lost issuer responses and attempt fencing.

The child pipe is trusted and bound to its attempt by the parent.
No network authentication or durable client-session identity is claimed.
"""
from pathlib import Path
import select
import signal
import subprocess
import sys
import tempfile
from issuer_sqlite_crash_recovery import provision, reserve, frontier, require

class Client:
    def __init__(self, limit):
        self.limit = limit
        self.counter = 0
        self.pending = None
        self.last = 0
    def begin(self):
        require(self.pending is None, "attempt already pending")
        if self.counter == self.limit:
            return None
        self.counter += 1
        self.pending = self.counter
        return self.pending
    def timeout(self, attempt):
        if self.pending == attempt:
            self.pending = None
    def receive(self, attempt, value):
        # Only call with a reply from the trusted, attempt-bound child.
        if self.pending is None or self.pending != attempt:
            return False
        require(type(value) is int and value > self.last, "nonmonotonic authority")
        self.last = value
        self.pending = None
        return True

def start(anchor, attempt):
    proc = subprocess.Popen([sys.executable, __file__, "--child", str(anchor)],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE)
    return attempt, proc

def line(proc):
    ready, _, _ = select.select([proc.stdout], [], [], 15)
    require(bool(ready), "response timeout")
    return proc.stdout.readline()

def committed(handle):
    require(line(handle[1]) == b"COMMITTED\n", "reservation not committed")

def deliver(handle):
    attempt, proc = handle
    proc.stdin.write(b"reply\n")
    proc.stdin.flush()
    out, err = proc.communicate(timeout=15)
    require(proc.returncode == 0 and not err, (proc.returncode, out, err))
    return attempt, int(out.strip())

def kill(handle):
    proc = handle[1]
    proc.kill()
    out, err = proc.communicate(timeout=15)
    require(proc.returncode == -signal.SIGKILL and not out and not err,
            (proc.returncode,out,err))

def worker(anchor):
    n = reserve(anchor)
    if n is None:
        print("EXHAUSTED",flush=True)
        return
    print("COMMITTED",flush=True)
    require(sys.stdin.buffer.readline() == b"reply\n", "bad release barrier")
    print(n,flush=True)

def main():
    with tempfile.TemporaryDirectory() as root:
        anchor = Path(root)/"anchor.db"
        provision(anchor,4)
        client=Client(4)
        handles=[]
        try:
            first=start(anchor,client.begin()); handles.append(first)
            committed(first)
            # The durable commit survives an actual lost response.
            kill(first)
            client.timeout(first[0])
            require(frontier(anchor)==1,"lost response rewound authority")
            second=start(anchor,client.begin()); handles.append(second)
            committed(second)
            client.timeout(second[0])
            third=start(anchor,client.begin()); handles.append(third)
            committed(third)
            current=deliver(third)
            require(current==(3,3) and client.receive(*current),"retry not fresh")
            # A delayed response arrives after a newer reply, and while
            # another attempt is pending. It must not clear that attempt.
            fourth=start(anchor,client.begin()); handles.append(fourth)
            committed(fourth)
            stale=deliver(second)
            require(stale==(2,2) and not client.receive(*stale),"stale reply accepted")
            require(client.pending==4,"stale reply cleared current attempt")
            require(not client.receive(*current),"duplicate reply accepted")
            final=deliver(fourth)
            require(final==(4,4) and client.receive(*final),"final reply lost")
            require(not client.receive(*final),"duplicate final reply accepted")
            require(client.begin() is None,"attempt counter reused")
            require(reserve(anchor) is None and frontier(anchor)==4,"issuer wrap")
            # Negative control: removing attempt matching allows a stale
            # response to clear the current pending attempt before delivery.
            class MissingFence(Client):
                def receive(self, attempt, value):
                    if self.pending is None:
                        return False
                    return super().receive(self.pending, value)
            reference=Client(3)
            mutant=MissingFence(3)
            for candidate in (reference, mutant):
                candidate.begin()
                candidate.timeout(1)
                candidate.begin()
            old_reply=(1,1)
            require(not reference.receive(*old_reply) and reference.pending==2,
                    "reference accepted stale reply")
            require(mutant.receive(*old_reply) and mutant.pending is None,
                    "missing-fence mutant not detected")
        finally:
            for _,proc in handles:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate(timeout=15)
    print("PASS lost response: SIGKILL after commit; fresh retry; delayed and duplicate replies denied; final identity and attempt exhaustion; missing-fence negative control")

if __name__=="__main__":
    if len(sys.argv)>1 and sys.argv[1]=="--child":
        worker(sys.argv[2])
    else:
        main()
