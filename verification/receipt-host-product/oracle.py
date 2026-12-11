#!/usr/bin/env python3
"""Bounded differential replay of two live ledgers, two slots each.
The model uses independent live-handle maps, not production token internals.
Trusted host APIs only; not a proof of all schedules or physical reclamation.
"""
import itertools
import subprocess
import sys

CHARGES = [(1,0),(0,2),(3,0),(0,4),(2,1),(1,2),(4,1),(1,4)]
OWNER = [0,0,1,1,0,0,1,1]
CAP = 8

def require(ok, message):
    if not ok:
        raise RuntimeError(message)

def scenario(choices):
    ops = [(0, OWNER[i], i) for i in range(4)]
    ops += [(1, x // 4, x % 4) for x in choices]
    ops += [(0, OWNER[i], i) for i in range(4,8)]
    # Test every handle against both live ledgers, foreign first.
    ops += [(1, l, i) for i in range(8) for l in (1-OWNER[i],OWNER[i])]
    # Duplicate every successful or denied historical handle.
    ops += [(1, OWNER[i], i) for i in range(8)]
    return ops

def reference(ops):
    live = [{},{}]
    rows = []
    def snapshot():
        return [sum(v[p] for v in ledger.values()) for ledger in live for p in range(2)]
    for kind, ledger, handle in ops:
        entries=live[ledger]
        before=snapshot()
        if kind == 0:
            charge=CHARGES[handle]
            ok=len(entries)<2 and all(before[2*ledger+p]+charge[p]<=CAP for p in range(2))
            if ok:
                entries[handle]=charge
        else:
            ok=handle in entries
            if ok:
                del entries[handle]
        after=snapshot()
        require(after[2*(1-ledger):2*(1-ledger)+2]==before[2*(1-ledger):2*(1-ledger)+2], "peer frame")
        if not ok:
            require(before==after,"denied transition changed state")
        rows.append(" ".join(map(str,[int(ok),*after])))
    require(snapshot()==[0,0,0,0],"final conservation")
    return rows

def main():
    require(len(sys.argv)>1,"supply actual host adapter command")
    inputs=[]
    expected=[]
    for choices in itertools.product(range(8),repeat=4):
        ops=scenario(choices)
        inputs.append(" ".join(str(v) for op in ops for v in op))
        expected.extend(reference(ops))
    require(len(inputs)==4096 and len(expected)==147456,"census drift")
    result=subprocess.run(sys.argv[1:],input="\n".join(inputs)+"\n",text=True,capture_output=True,timeout=120)
    require(result.returncode==0 and not result.stderr, f"adapter failed {result.returncode}: {result.stderr[:2000]}")
    actual=result.stdout.splitlines()
    require(len(actual)==len(expected),f"row count {len(actual)} expected {len(expected)}")
    for i,(a,b) in enumerate(zip(actual,expected)):
        require(a==b,f"trace {i//36} operation {i%36}: actual {a!r} expected {b!r}")
    print("RECEIPT_HOST_PRODUCT_PASS traces=4096 transitions=147456 two_live_ledgers two_slots HOST_ONLY")
if __name__=="__main__":
    main()
