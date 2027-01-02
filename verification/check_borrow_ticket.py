from collections import deque, Counter
from itertools import product
# Exhaustive reduced-domain lifecycle: generations 1..3, tickets 0..3.
GMAX=TMAX=3
start=(1,0,0,0,0,0)
def step(s,act,token,ticket):
    g,p,x,y,u,v=s
    if token!=g: return s
    m=[x,y]; ts=[u,v]
    if act<4:
        i=act//2; mode=1+act%2
        if p==0 and m[i]==0 and ts[i]<TMAX and (m[1-i]==0 if mode==2 else m[1-i]!=2):
            m[i]=mode;ts[i]+=1
    elif act<6:
        i=act-4
        if p<2 and m[i] and ticket==ts[i]: m[i]=0
    elif act==6 and p==0: p=1
    elif act==7 and p==1 and not any(m): p=2
    elif act==8 and p==2 and g<GMAX: g+=1;p=3;ts=[0,0]
    elif act==9 and p==3: p=0
    return (g,p,*m,*ts)
seen={start}; todo=deque([start]);counts=Counter()
while todo:
    s=todo.popleft();g,p,x,y,u,v=s
    for act,token,ticket in product(range(11),range(5),range(5)):
        n=step(s,act,token,ticket);ng,np,nx,ny,nu,nv=n
        counts['transitions']+=1;counts['changed' if n!=s else 'unchanged']+=1
        assert 1<=ng<=GMAX and 0<=np<=3 and all(0<=i<=2 for i in (nx,ny)) and all(0<=i<=TMAX for i in (nu,nv))
        assert not (nx==2 and ny or ny==2 and nx)
        assert not (np>=2 and (nx or ny))
        assert not (nx and not nu or ny and not nv)
        assert np!=3 or (nu==nv==0)
        if token!=g: assert n==s
        if ng==g: assert nu>=u and nv>=v
        if p==1 and act<4: assert n==s
        if p==1 and (x or y) and act==7: assert n==s
        if act in (4,5) and ticket!=(u,v)[act-4]: assert n==s
        if p==0 and act<4 and (u,v)[act//2]==TMAX: assert n==s
        if n not in seen: seen.add(n);todo.append(n)
print('BORROW_TICKET_BOUNDED_PASS', 'states='+str(len(seen)), *[f'{k}={v}' for k,v in counts.items()])
