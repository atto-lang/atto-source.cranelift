from itertools import product
from collections import Counter

def compositions(total, count):
    if count == 1:
        yield (total,)
    else:
        for first in range(total + 1):
            for rest in compositions(total-first,count-1):
                yield (first, *rest)

def valid(s, accepted, capacity, carriers):
    q,r,d,o,done,retired,w,p,returned=s
    return (min(s[:-1])>=0 and q<=capacity and w<=carriers and r+p<=w
            and q+r+d+o+done+retired==accepted and (not returned or q==d==0))

def rank(s):
    q,r,d,o,_,_,w,p,returned=s
    return 2*q+r+d+o+w+p+int(not returned)

def physical(s):
    q,r,d,o,_,_,w,p,_=s
    return q+r+d+o+w+p==0

def successors(s):
    q,r,d,o,done,retired,w,p,returned=s
    if q and p: yield 'claim',(q-1,r+1,d,o,done,retired,w,p-1,returned)
    if q and not returned: yield 'remove-own',(q-1,r,d+1,o,done,retired,w,p,returned)
    if q: yield 'remove-other',(q-1,r,d,o+1,done,retired,w,p,returned)
    if d: yield 'settle-own',(q,r,d-1,o,done,retired+1,w,p,returned)
    if o: yield 'settle-other',(q,r,d,o-1,done,retired+1,w,p,returned)
    if r: yield 'finish',(q,r-1,d,o,done+1,retired,w,p,returned)
    if p: yield 'abandon',(q,r,d,o,done,retired,w,p-1,returned)
    if w>r+p: yield 'exit',(q,r,d,o,done,retired,w-1,p,returned)
    if not returned and q==d==0: yield 'return-own',(q,r,d,o,done,retired,w,p,True)

def require(condition, label, s, t=None):
    if not condition: raise RuntimeError((label,s,t))

counts=Counter(); kinds=Counter()
for accepted,capacity,carriers in product(range(9),range(1,5),range(1,5)):
    for tasks in compositions(accepted,6):
        q,r,d,o,done,retired=tasks
        if q>capacity: continue
        for w in range(r,carriers+1):
            for p in range(w-r+1):
                for returned in (False,True):
                    s=(*tasks,w,p,returned)
                    if not valid(s,accepted,capacity,carriers): continue
                    counts['states']+=1
                    rs=rank(s); edges=list(successors(s))
                    require(rs>=0,'nonnegative',s)
                    require(bool(edges)==(rs>0),'progress iff positive rank',s)
                    require((rs==0)==(physical(s) and returned),'terminal rank',s)
                    require(not physical(s) or done+retired==accepted,'physical conservation',s)
                    if returned and not physical(s): counts['returned-not-physical']+=1
                    for name,t in edges:
                        counts['transitions']+=1; kinds[name]+=1
                        require(valid(t,accepted,capacity,carriers),'invariant',s,t)
                        require(rank(t)<rs,'strict decrease',s,t)
                        require(not physical(s) or physical(t),'physical stable',s,t)
                        require(not returned or t[-1],'return stable',s,t)
                        require(t[0]<=q,'no late publication',s,t)
require(counts == Counter({'states':255826, 'transitions':995310, 'returned-not-physical':35716}), 'enumeration census', counts)
print(dict(counts)); print(dict(kinds)); print('PASS: all 9 transition types covered' if len(kinds)==9 else 'FAIL')
require(len(kinds)==9,'coverage',kinds)
