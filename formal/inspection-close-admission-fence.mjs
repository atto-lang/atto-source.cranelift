// Bounded close/admission reference, two grants, at most two attempts each, one physical credit.
// Atomic abstract admission and close; does not prove JVM monitor refinement or liveness.
function verifyInspectionCloseAdmission(){
  // Two grants, two request attempts each, one shared physical credit.
  // Normal transition is atomic under the directory admission/close monitor.
  const init={closed:false,used:0,p:[0,0],attempts:[0,0],checked:[false,false],seenPending:false};
  const k=JSON.stringify;
  const mutate=(s,i,patch)=>({...s,...patch,p:[...s.p],attempts:[...s.attempts],checked:[...s.checked]});
  function successors(s,m){
    const out=[];const add=(op,n)=>out.push([op,n]);
    if(!s.closed&&s.used===0)add("close",{...s,closed:true});
    if(m==="close-with-debt"&&!s.closed&&s.used>0)add("close-with-debt",{...s,closed:true});
    for(let i=0;i<2;i++){
      if(s.p[i]===0&&s.attempts[i]<2){
        if(m==="split-admission"&&!s.checked[i]&&!s.closed){const n=mutate(s,i,{});n.checked[i]=true;add(`validate${i}`,n);}
        const allowed=m==="split-admission"?s.checked[i]:!s.closed;
        if(allowed&&(s.used<1||m==="omit-capacity")){
          const n=mutate(s,i,{used:s.used+1});n.p[i]=1;n.attempts[i]++;n.checked[i]=false;add(`admit${i}`,n);
        }
      }
      if(s.p[i]===1){const n=mutate(s,i,{});n.p[i]=2;add(`start${i}`,n);}
      if(s.p[i]===1){const n=mutate(s,i,{used:s.used-(m==="timeout-release"?1:0)});n.p[i]=3;add(`revoke${i}`,n);}
      if(s.p[i]===2||s.p[i]===3||s.p[i]===1){
        const n=mutate(s,i,{used:s.used-1});n.p[i]=0;add(`retire${i}`,n);
      }
    }
    return out;
  }
  function invariant(s){
    if(s.used!==s.p.filter(p=>p!==0).length||s.used<0||s.used>1)return "physical debt conservation";
    if(s.closed&&s.used!==0)return "closed facade owns physical debt";
    return null;
  }
  function explore(m){
    const q=[[init,[]]],seen=new Set([k(init)]);let edges=0;
    const covers={closeFirst:false,admissionFirst:false,revokedDebt:false,reuse:false,closedAfterDrain:false};
    for(let i=0;i<q.length;i++){
      const [s,trace]=q[i],error=invariant(s);
      if(error)return {error,trace,states:seen.size,edges};
      covers.closeFirst ||= s.closed&&s.attempts.every(a=>a===0);
      covers.admissionFirst ||= !s.closed&&s.used===1;
      covers.revokedDebt ||= s.used===1&&s.p.includes(3);
      covers.reuse ||= s.attempts.some(a=>a===2);
      covers.closedAfterDrain ||= s.closed&&s.attempts.some(a=>a>0);
      for(const [op,n] of successors(s,m)){
        edges++;const h=k(n);if(!seen.has(h)){seen.add(h);q.push([n,[...trace,op]]);}
      }
    }
    return {states:seen.size,edges,covers};
  }
  const baseline=explore("");
  if(baseline.error||!Object.values(baseline.covers).every(Boolean))throw Error(JSON.stringify(baseline));
  const mutants=Object.fromEntries(["split-admission","close-with-debt","omit-capacity","timeout-release"].map(m=>[m,explore(m)]));
  if(!Object.values(mutants).every(m=>m.error&&m.trace.length))throw Error(JSON.stringify(mutants));
  return {baseline,mutants};
}
console.log(JSON.stringify(verifyInspectionCloseAdmission()));
