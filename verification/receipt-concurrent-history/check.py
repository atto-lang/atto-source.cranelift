#!/usr/bin/env python3
"""Bounded linearizability checker for real two-ledger host API histories.
Invocation and response bracket each operation; no claim of exhaustive schedules.
"""
import itertools
import subprocess
import sys

ROUNDS=192
OPS=5
def require(ok,msg):
    if not ok: raise RuntimeError(msg)

def serial(order):
    a=[1,2]; b=[3,4]; old=True; slots=2; results={}
    for op in order:
        if op in (0,1):
            ok=old
            if ok: a[0]-=1;old=False;slots-=1
            results[op]=(int(ok),0,0)
        elif op==2:
            results[op]=(0,0,0)
        elif op==3:
            ok=slots<2
            if ok: a[0]+=2;a[1]+=1;slots+=1
            results[op]=(int(ok),0,0)
        else:
            results[op]=(1,*a)
    return results,tuple(a+b)

def accepts(events,final):
    require(set(events)==set(range(OPS)),"missing/duplicate operation")
    ticks=[t for e in events.values() for t in e[:2]]
    require(sorted(ticks)==list(range(1,2*OPS+1)),"invalid event clock")
    require(all(e[0]<e[1] and e[2] in (0,1) for e in events.values()),"invalid event")
    edges=[(i,j) for i,j in itertools.permutations(events,2) if events[i][1]<events[j][0]]
    for order in itertools.permutations(range(OPS)):
        pos={v:i for i,v in enumerate(order)}
        if any(pos[i]>pos[j] for i,j in edges):continue
        expected,state=serial(order)
        if state==final and all(events[i][2:]==expected[i] for i in events):return True
    return False

def controls():
    order=(0,1,2,3,4);result,final=serial(order)
    ev={op:(2*i+1,2*i+2,*result[op]) for i,op in enumerate(order)}
    require(accepts(ev,final),"positive control")
    for op,wrong in [(1,(1,0,0)),(2,(1,0,0)),(3,(0,0,0)),(4,(1,9,9))]:
        bad=dict(ev);bad[op]=(*bad[op][:2],*wrong)
        require(not accepts(bad,final),"accepted wrong operation "+str(op))
    require(not accepts(ev,(0,0,3,4)),"accepted wrong final state")
    # A legal serial order becomes impossible when real-time precedence is reversed.
    other,otherfinal=serial((3,0,1,2,4))
    bad={op:(*ev[op][:2],*other[op]) for op in ev}
    require(not accepts(bad,otherfinal),"ignored real-time precedence")
    print("HISTORY_CONTROLS_PASS positive=1 negative=6")

def main():
    controls()
    require(len(sys.argv)>1,"actual adapter required")
    p=subprocess.run(sys.argv[1:],capture_output=True,text=True,timeout=120)
    require(p.returncode==0 and not p.stderr,"adapter failure: "+p.stderr[:2000])
    lines=p.stdout.splitlines();require(len(lines)==ROUNDS*6,"history census")
    successes=denials=overlaps=0
    for r in range(ROUNDS):
        events={}
        for line in lines[r*6:r*6+5]:
            v=list(map(int,line.split()));require(len(v)==7 and v[0]==r,"event format")
            _,op,*event=v;require(op not in events,"duplicate op");events[op]=tuple(event)
        f=lines[r*6+5].split();require(len(f)==6 and f[:2]==["F",str(r)],"final format")
        final=tuple(map(int,f[2:]))
        require(accepts(events,final),f"nonlinearizable round {r}: {events} {final}")
        if r%3==1:require(events[0][:2]==(1,2) and events[3][2]==1,"release-first coverage")
        if r%3==2:require(events[3][:2]==(1,2) and events[3][2]==0,"reserve-first coverage")
        group=[e for op,e in events.items() if not (r%3==1 and op==0 or r%3==2 and op==3)]
        require(max(e[0] for e in group)<min(e[1] for e in group),"concurrent calls did not overlap")
        overlaps+=1
        successes+=events[3][2];denials+=1-events[3][2]
    require(successes>=64 and denials>=64 and overlaps==ROUNDS,"coverage")
    print(f"RECEIPT_HISTORY_PASS histories={ROUNDS} operations={ROUNDS*OPS} overlapping={overlaps} reserve_success={successes} reserve_denial={denials} HOST_ONLY")
if __name__=="__main__":main()
