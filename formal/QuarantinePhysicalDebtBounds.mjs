// Standalone bounded reference; no backend equivalence or universal liveness claim.
function verifyQuarantineBounds() {
  const require = (ok, message) => { if (!ok) throw new Error(message); };
  const [T,F,Q,L,R,C,N,P,G,H,D,A,E] = Array.from({length:13},(_,i)=>i);
  const init = [0,0,0,0,0,0,1,0,1,0,0,0,0];
  const ops = ['admit','claim','finish','discard','reserve','release','cancel','fail','beginCallback','finishCallback','failCallback','publish','notify','quarantine'];
  const key = s=>s.join(',');
  const debt = s=>s[Q]+s[L]+s[R];
  function transition(s,op,a,r) {
    const t=s.slice();
    switch(op) {
      case 0: if(!s[T]&&s[A]<a){t[Q]++;t[A]++;} break;
      case 1: if(s[Q]&&!s[L]){t[Q]--;t[L]=1;} break;
      case 2: if(s[L]){t[L]=0;t[E]++;} break;
      case 3: if(s[Q]){t[Q]--;t[E]++;} break;
      case 4: if(!s[T]&&s[R]<r)t[R]++; break;
      case 5: if(s[R])t[R]--; break;
      case 6: t[T]=1; break;
      case 7: if(s[G]&&!s[D]){t[T]=1;t[F]=1;} break;
      case 8: if(s[G]&&s[T]&&!s[F]&&!debt(s)&&!s[C]&&!s[D])t[C]=1; break;
      case 9: if(s[C]&&!s[F]){t[C]=0;t[D]=1;t[G]=0;} break;
      case 10: if(s[C]){t[C]=0;t[F]=1;t[T]=1;} break;
      case 11: if(s[T]&&!s[P]&&!s[L]&&!s[C]&&(s[F]||s[D]))t[P]=1; break;
      case 12: if(s[P]&&s[N])t[N]=0; break;
      case 13: if(s[G]&&s[T]&&s[F]&&!debt(s)&&!s[C]){t[G]=0;t[H]=1;} break;
      default: throw new Error('unknown operation');
    }
    return t;
  }
  function valid(s,a,r) {
    return s[A]===s[Q]+s[L]+s[E]&&s[Q]>=0&&s[E]>=0&&s[E]<=s[A]&&s[A]<=a&&s[R]>=0&&s[R]<=r&&s[L]>=0&&s[L]<=1&&
      (!!s[G]||!(debt(s)||s[C]))&&(!s[H]||(s[F]&&s[T]&&!s[D]&&!s[G]))&&
      (!s[D]||(s[T]&&!s[F]&&!s[G]))&&(!s[P]||(s[T]&&(s[F]||s[D])))&&
      (!!s[N]||!!s[P])&&(!s[C]||(s[G]&&s[T]&&!debt(s)))&&!(s[H]&&s[D]);
  }
  function monotone(s,t) {
    return t[A]>=s[A]&&t[E]>=s[E]&&t[T]>=s[T]&&t[F]>=s[F]&&t[P]>=s[P]&&t[N]<=s[N]&&t[G]<=s[G]&&t[H]>=s[H]&&t[D]>=s[D]&&(!s[T]||(t[A]===s[A]&&t[R]<=s[R]));
  }
  function explore(a,r) {
    const states=[init],index=new Map([[key(init),0]]),pred=[[]];
    let edges=0,changes=0,terminal=0;
    const controls = new Set();
    for(let i=0;i<states.length;i++){
      const s=states[i];
      require(valid(s,a,r),'invalid reached state');
      terminal+=s[T];
      for(let op=0;op<ops.length;op++){
        const t=transition(s,op,a,r),k=key(t);
        require(valid(t,a,r)&&monotone(s,t),'invalid transition '+ops[op]);
        edges++; changes+=Number(k!==key(s));
        if(!index.has(k)){index.set(k,states.length);states.push(t);pred.push([]);}
        pred[index.get(k)].push(i);
      }
      // Independent invariant mutation controls on reached states.
      const candidates=[
        ['lostReceipt',E,s[E]+1],
        ['retireWithDebt',G,0],
        ['notificationWithoutPublication',N,0],
        ['admitBeyondBound',A,a+1],
        ['revokerBeyondBound',R,r+1],
        ['liveBeyondBound',L,2]
      ];
      for(const [name,field,value] of candidates){
        const t=s.slice();t[field]=value;
        if(!valid(t,a,r))controls.add(name);
      }
    }
    // Reverse reachability: every reached terminal state has SOME path to
    // physical settlement and notification; not a fairness/liveness theorem.
    const quiet=states.flatMap((s,i)=>!s[G]&&!s[N]?[i]:[]);
    const reachable=new Set(quiet),work=quiet.slice();
    for(let i=0;i<work.length;i++)for(const j of pred[work[i]])if(!reachable.has(j)){reachable.add(j);work.push(j);}
    require(states.every((s,i)=>!s[T]||reachable.has(i)),'terminal settlement unreachable');
    require(controls.size===6,'missing negative control');
    return {states:states.length,edges,changes,terminal,quiet:quiet.length,controls:controls.size};
  }
  const total={configurations:0,states:0,edges:0,changes:0,terminal:0,quiet:0,controls:0};
  for(let a=1;a<=8;a++)for(let r=0;r<=5;r++){
    const x=explore(a,r);
    if(a===3&&r===2)require(x.states===272&&x.edges===3808&&x.changes===804,'baseline mismatch');
    total.configurations++;for(const k of Object.keys(x))total[k]+=x[k];
  }
  require(total.states===31932&&total.edges===447048&&total.changes===106932,'sweep mismatch');
  return total;
}
console.log(JSON.stringify(verifyQuarantineBounds()));
