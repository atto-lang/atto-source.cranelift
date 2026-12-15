// MODEL_ONLY: two registrar slots, finite capacities and generation; truthful frees.
function verifyPoolLifecycle(){
  // Bounded two registrar / two pool slots, capacity in units, independently
  // supplied caller identity, exact issued generation and truthful free event.
  const MAX=2,key=JSON.stringify,blank=(g=0)=>({g,phase:"empty",req:0,held:0});
  const sum=(s,f)=>s.slots.reduce((n,x)=>n+f(x),0);
  const reserved=s=>sum(s,x=>x.req),live=s=>sum(s,x=>x.held),count=s=>sum(s,x=>Number(x.phase!=="empty"));
  const actions=[];
  for(let slot=0;slot<2;slot++)for(let caller=0;caller<2;caller++){
    for(let req=1;req<=2;req++)actions.push({op:"admit",slot,caller,req});
    for(let g=1;g<=MAX;g++)for(const op of ["alloc","abort","publish","close","free"])actions.push({op,slot,caller,g});
  }
  const mutants=["skip-byte-cap","skip-slot-cap","early-publish","abort-leaks","close-refunds","ignore-generation","ignore-caller","wrap-generation","free-before-close"];
  function step(s,a,m=""){
    const x=s.slots[a.slot],t={...s,slots:[...s.slots]},n={...x};let ok=false;
    if(a.caller!==a.slot&&m!=="ignore-caller")return {t:s,ok};
    if(a.op==="admit"){
      if(x.phase==="empty"&&(x.g<MAX||m==="wrap-generation")&&(reserved(s)+a.req<=s.cap||m==="skip-byte-cap")&&(count(s)<s.poolCap||m==="skip-slot-cap")){
        Object.assign(n,{g:x.g===MAX?1:x.g+1,phase:"staging",req:a.req,held:0});ok=true;
      }
    }else if(a.g===x.g||m==="ignore-generation"){
      switch(a.op){
        case "alloc":if(x.phase==="staging"&&x.held<x.req){n.held++;ok=true;}break;
        case "abort":if(x.phase==="staging"){Object.assign(n,blank(x.g));if(m==="abort-leaks")n.held=x.held;ok=true;}break;
        case "publish":if(x.phase==="staging"&&(x.held===x.req||m==="early-publish")){n.phase="published";ok=true;}break;
        case "close":if(x.phase==="published"){n.phase="retiring";if(m==="close-refunds")Object.assign(n,blank(x.g));ok=true;}break;
        case "free":if(x.phase==="retiring"||(m==="free-before-close"&&x.phase==="published")){Object.assign(n,blank(x.g));ok=true;}break;
      }
    }
    if(!ok)return {t:s,ok};
    t.slots[a.slot]=n;return {t,ok};
  }
  const assert=(p,m)=>{if(!p)throw Error(m)};
  function invariant(s){
    assert(reserved(s)<=s.cap&&count(s)<=s.poolCap&&live(s)<=reserved(s),"capacity conservation");
    for(const x of s.slots){
      assert(x.g>=0&&x.g<=MAX,"generation domain");
      assert(x.held>=0&&x.held<=x.req,"physical allocation bounds");
      if(x.phase==="empty")assert(x.req===0&&x.held===0,"empty slot retains no storage");
      else assert(x.g>0&&x.req>0,"issued nonempty reservation");
      if(x.phase==="published"||x.phase==="retiring")assert(x.held===x.req,"fully initialized publication");
    }
  }
  function check(s,a,r){
    const {t,ok}=r,x=s.slots[a.slot],n=t.slots[a.slot];
    invariant(t);
    const auth=a.caller===a.slot;
    let expected=false;
    if(a.op==="admit")expected=auth&&x.phase==="empty"&&x.g<MAX&&s.cap-reserved(s)>=a.req&&s.poolCap-count(s)>0;
    else if(auth&&a.g===x.g){
      if(a.op==="alloc")expected=x.phase==="staging"&&x.held<x.req;
      if(a.op==="abort")expected=x.phase==="staging";
      if(a.op==="publish")expected=x.phase==="staging"&&x.held===x.req;
      if(a.op==="close")expected=x.phase==="published";
      if(a.op==="free")expected=x.phase==="retiring";
    }
    assert(ok===expected,"exact transition authorization");
    if(!ok){assert(key(t)===key(s),"rejected state changed");return;}
    assert(key(t.slots[1-a.slot])===key(s.slots[1-a.slot]),"peer changed");
    assert(n.g===(a.op==="admit"?x.g+1:x.g),"monotonic generation");
    let dr=0,dh=0;
    if(a.op==="admit")dr=a.req;
    if(a.op==="alloc")dh=1;
    if(a.op==="abort"||a.op==="free"){dr=-x.req;dh=-x.held;}
    assert(reserved(t)-reserved(s)===dr&&live(t)-live(s)===dh,"paired accounting delta");
    if(a.op==="publish")assert(n.phase==="published","publication phase");
    if(a.op==="close")assert(n.phase==="retiring","close retains retirement debt");
  }
  const killed={},coverage={byteDenial:0,slotDenial:0,partialAbort:0,publish:0,free:0,staleIssued:0,foreign:0,exhaustion:0};let states=0,attempts=0;
  for(let cap=0;cap<=3;cap++)for(let poolCap=0;poolCap<=2;poolCap++){
    const initial={cap,poolCap,slots:[blank(),blank()]};
    const queue=[{s:initial,path:[]}],seen=new Set([key(initial)]);
    for(let i=0;i<queue.length;i++){
      const {s,path}=queue[i];invariant(s);
      for(const a of actions){
        const r=step(s,a),x=s.slots[a.slot];check(s,a,r);attempts++;
        if(a.op==="admit"&&!r.ok&&a.caller===a.slot&&x.phase==="empty"&&x.g<MAX){
          if(reserved(s)+a.req>cap&&count(s)<poolCap)coverage.byteDenial++;
          if(reserved(s)+a.req<=cap&&count(s)>=poolCap)coverage.slotDenial++;
        }
        if(a.op==="admit"&&!r.ok&&a.caller===a.slot&&x.phase==="empty"&&x.g===MAX)coverage.exhaustion++;
        if(a.op==="abort"&&r.ok&&x.held>0&&x.held<x.req)coverage.partialAbort++;
        if(a.op==="publish"&&r.ok)coverage.publish++;
        if(a.op==="free"&&r.ok)coverage.free++;
        if(a.op!=="admit"&&!r.ok&&a.caller===a.slot&&a.g<x.g&&x.phase!=="empty")coverage.staleIssued++;
        if(a.caller!==a.slot&&!r.ok)coverage.foreign++;
        const k=key(r.t);if(!seen.has(k)){seen.add(k);queue.push({s:r.t,path:[...path,a]});}
        for(const m of mutants)if(!killed[m])try{check(s,a,step(s,a,m));}catch(e){killed[m]={cap,poolCap,why:e.message,trace:[...path,a]};}
      }
    }
    states+=seen.size;
  }
  assert(Object.values(coverage).every(x=>x>0),"vacuous coverage");
  assert(Object.keys(killed).length===mutants.length,"surviving mutant "+mutants.filter(x=>!killed[x]));
  return {scope:"MODEL_ONLY",states,attempts,coverage,mutants:killed};
}
const result=verifyPoolLifecycle();
if(result.states!==876 || result.attempts!==42048 || Object.keys(result.mutants).length!==9)throw Error('unexpected fixed point');
console.log(JSON.stringify(result));
