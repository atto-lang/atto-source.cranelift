function verifyCleanupIdentity() {
  // MODEL_ONLY: two incarnations, two invocations, two reused resources, two tickets.
  // All callbacks nonthrowing, all transitions linearized. Third park quarantines debt.
  const initial={g:0,i:0,phase:"body",reason:null,r:1,t:0,retired:0,issued:0,transfer:false};
  const id=(g,i,r,t)=>((g*2+i)*2+r)*2+t;
  const token=n=>[(n>>3)&1,(n>>2)&1,(n>>1)&1,n&1];
  const current=s=>[s.g,s.i,s.r,s.t];
  const key=s=>JSON.stringify(s);
  const eq=(a,b)=>key(a)===key(b);
  const assert=(ok,msg)=>{if(!ok)throw Error(msg);};
  const ops=["return","fault","cancel","park","resume","retire","publish","next",...Array.from({length:16},(_,n)=>"complete:"+n)];
  function step(s,op,mut) {
    const t={...s};
    if(s.phase==="quarantine")return s;
    if(s.phase==="terminal") {
      if(op==="next"&&s.g*2+s.i<3){
        const n=s.g*2+s.i+1;
        return {...initial,g:n>>1,i:n&1,issued:s.issued};
      }
      return s;
    }
    if(s.phase==="body"&&["return","fault","cancel"].includes(op)){
      t.reason=op;t.phase="callback";
    } else if(op==="cancel"&&s.reason==="return")t.reason="cancel";
    else if(op==="park"&&s.phase==="callback") {
      if(s.t===2){t.phase="quarantine";return t;}
      const n=id(s.g,s.i,s.r,s.t);
      t.issued|=1<<n;t.phase="pending";
    } else if(op.startsWith("complete:")&&s.phase==="pending") {
      const n=Number(op.slice(9));
      if(!(s.issued&(1<<n)))return s;
      const v=token(n);
      const omitted=["omitActor","omitInvocation","omitResource","omitTicket"].indexOf(mut);
      if(v.every((x,j)=>j===omitted||x===current(s)[j]))t.phase="ready";
    } else if(op==="resume"&&s.phase==="ready"){
      t.t++;t.phase="callback";
    } else if(op==="retire"&&s.phase==="callback"&&s.t===2) {
      t.retired|=1<<s.r;t.t=0;
      if(s.r===1)t.r=0;
      else t.phase="publish";
    } else if(op==="publish"&&s.phase==="publish"){
      t.phase="terminal";t.transfer=s.reason==="return";
    }
    return t;
  }
  function invariant(s) {
    assert(s.g>=0&&s.g<2&&s.i>=0&&s.i<2,"identity domain");
    assert(s.t>=0&&s.t<=2,"bounded ticket");
    assert([0,2,3].includes(s.retired),"reverse-order retirement");
    assert(s.transfer===(s.phase==="terminal"&&s.reason==="return"),"transfer only on normal publication");
    if(s.phase==="terminal"||s.phase==="publish")assert(s.retired===3,"all cleanup debt retired");
    if(["callback","pending","ready","quarantine"].includes(s.phase)){
      assert((s.retired&(1<<s.r))===0,"active resource not retired");
      assert(s.r===(s.retired===0?1:0),"active resource order");
    }
    if(s.phase==="pending"||s.phase==="ready")assert(s.t<2&&(s.issued&(1<<id(...current(s))))!==0,"pending issued ticket");
  }
  function check(s,t,op) {
    invariant(s);invariant(t);
    if(s.phase==="quarantine"||(s.phase==="terminal"&&op!=="next"))assert(eq(s,t),"terminal absorption");
    if(s.reason==="fault"&&op!=="next")assert(t.reason==="fault","latched fault retained");
    if(op.startsWith("complete:")){
      const n=Number(op.slice(9)), v=token(n);
      const accept=s.phase==="pending"&&(s.issued&(1<<n))!==0&&eq(v,current(s));
      assert(eq(t,accept?{...s,phase:"ready"}:s),"completion identity or duplicate violation");
    }
    if(op==="cancel"&&s.phase!=="body")assert(s.retired===t.retired&&s.r===t.r&&s.t===t.t&&s.phase===t.phase,"cancel cannot retire or resume");
    if(op==="park"&&s.phase==="callback"&&s.t===2)assert(t.phase==="quarantine"&&t.retired===s.retired,"ticket exhaustion retains debt");
  }
  function explore(mut) {
    const queue=[{s:initial,trace:[]}],seen=new Set([key(initial)]),witness=new Set();
    let edges=0,stale=0,accepted=0;
    for(let i=0;i<queue.length;i++){
      const {s,trace}=queue[i];
      invariant(s);
      if(s.phase==="terminal")witness.add(s.g+":"+s.i+":"+s.reason);
      if(s.phase==="quarantine")witness.add("quarantine");
      for(const op of ops){
        const t=step(s,op,mut);edges++;
        try{check(s,t,op);}catch(e){return {bad:e.message,trace:[...trace,op]};}
        if(op.startsWith("complete:")&&s.phase==="pending"&&(s.issued&(1<<Number(op.slice(9))))!==0){
          if(eq(s,t))stale++;else accepted++;
        }
        const k=key(t);
        if(!seen.has(k)){
          assert(seen.size<20000,"state budget exhausted");seen.add(k);queue.push({s:t,trace:[...trace,op]});
        }
      }
    }
    return {states:queue.length,edges,stale,accepted,witness:[...witness].sort()};
  }
  const baseline=explore(null);
  assert(!baseline.bad,JSON.stringify(baseline));
  for(const g of [0,1])for(const i of [0,1])for(const r of ["return","fault","cancel"])assert(baseline.witness.includes(g+":"+i+":"+r),"unreachable terminal class");
  assert(baseline.witness.includes("quarantine")&&baseline.stale>0&&baseline.accepted>0,"vacuous coverage");
  const mutants={};
  for(const m of ["omitActor","omitInvocation","omitResource","omitTicket"]){
    const x=explore(m);assert(x.bad==="completion identity or duplicate violation","mutant survived: "+m);mutants[m]=x;
  }
  return {scope:"MODEL_ONLY",bounds:{incarnations:2,invocationsPerIncarnation:2,resources:2,ticketsPerResource:2},baseline,mutants};
}
console.log("GENERATION_CLEANUP_MODEL_PASS "+JSON.stringify(verifyCleanupIdentity()));
