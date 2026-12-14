// Research reference: composition of cleanup-ticket epoch v1 and provisional-return cleanup.
function verifyCleanupIdentityV2() {
  // Composition of #1223 (monotonic tickets) and #2045 (return escrow).
  // Bounded sequentially consistent abstract transitions, not runtime refinement.
  const assert=(p,m)=>{if(!p)throw Error(m)};
  const max=2, initial=(epoch=1,inv=1)=>({epoch,inv,phase:"idle",reason:null,escrow:false,done:[],resource:-1,ticket:0,transferred:false});
  const key=JSON.stringify, same=(a,b)=>key(a)===key(b);
  const order=s=>s.escrow?(s.reason==="cancel"?[1,0,2]:[1,0]):[2,1,0];
  const plain=["begin:return","begin:fault","begin:cancel","start","park","resume","finish","cancel","publish","next","restart"].map(op=>({op}));
  const completions=[];
  for(let epoch=1;epoch<=max;epoch++)for(let inv=1;inv<=max;inv++)for(let resource=0;resource<3;resource++)for(let ticket=1;ticket<=max;ticket++)completions.push({op:"complete",epoch,inv,resource,ticket});
  const actions=[...plain,...completions];
  function step(s,a,m="") {
    const t={...s,done:[...s.done]};
    if(a.op.startsWith("begin:")&&s.phase==="idle"){t.reason=a.op.slice(6);t.escrow=t.reason==="return";t.phase="drain";}
    else if(a.op==="start"&&s.phase==="drain"&&s.done.length<order(s).length){t.resource=order(s)[s.done.length];t.ticket=0;t.phase="callback";}
    else if(a.op==="park"&&s.phase==="callback"&&(s.ticket<max||m==="wrap-ticket")){t.ticket=s.ticket===max?1:s.ticket+1;t.phase="pending";}
    else if(a.op==="complete"&&s.phase==="pending"&&(a.epoch===s.epoch||m==="ignore-epoch")&&(a.inv===s.inv||m==="ignore-invocation")&&(a.resource===s.resource||m==="ignore-resource")&&(a.ticket===s.ticket||m==="ignore-ticket"))t.phase="ready";
    else if(a.op==="resume"&&s.phase==="ready")t.phase="callback";
    else if(a.op==="finish"&&s.phase==="callback"){t.done.push(s.resource);if(m==="double-release")t.done.push(s.resource);t.resource=-1;t.ticket=0;t.phase="drain";}
    else if(a.op==="cancel"&&s.reason==="return"&&s.phase!=="terminal"){t.reason="cancel";if(m==="cancel-retires"&&s.phase==="pending"){t.done.push(s.resource);t.phase="drain";t.resource=-1;t.ticket=0;}}
    else if(a.op==="publish"&&s.phase==="drain"&&(s.done.length===order(s).length||m==="early-publish")){t.phase="terminal";t.transferred=s.reason==="return";}
    else if(a.op==="next"&&s.phase==="terminal"&&(s.inv<max||m==="wrap-invocation"))return initial(s.epoch,s.inv===max?1:s.inv+1);
    else if(a.op==="restart"&&s.phase==="terminal"&&(s.epoch<max||m==="wrap-epoch"))return initial(s.epoch===max?1:s.epoch+1,1);
    return t;
  }
  function invariant(s) {
    assert(s.epoch>=1&&s.epoch<=max&&s.inv>=1&&s.inv<=max,"identity bounds");
    assert(s.ticket>=0&&s.ticket<=max,"ticket bounds");
    assert((s.phase==="idle")===(s.reason===null),"exit reason");
    assert(same(s.done,order(s).slice(0,s.done.length))&&s.done.length<=order(s).length,"ordered exactly-once retirement");
    const active=["callback","pending","ready"].includes(s.phase);
    assert(active===(s.resource>=0),"active resource");
    if(active)assert(s.resource===order(s)[s.done.length],"next resource");
    else assert(s.ticket===0,"orphan ticket");
    if(["pending","ready"].includes(s.phase))assert(s.ticket>0,"missing ticket");
    assert(s.transferred===(s.phase==="terminal"&&s.reason==="return"),"ownership publication");
    if(s.phase==="terminal")assert(s.done.length+Number(s.transferred)===3,"ownership conservation");
  }
  function check(s,t,a) {
    invariant(s);invariant(t);
    if(a.op==="complete"){
      const accept=s.phase==="pending"&&[a.epoch,a.inv,a.resource,a.ticket].every((v,i)=>v===[s.epoch,s.inv,s.resource,s.ticket][i]);
      assert(same(t,accept?{...s,phase:"ready"}:s),"exact completion identity");
    }
    if(s.phase==="terminal"&&!["next","restart"].includes(a.op))assert(same(s,t),"terminal absorbs old events");
    if(a.op==="park"&&s.phase==="callback")assert(same(t,s.ticket===max?s:{...s,phase:"pending",ticket:s.ticket+1}),"monotonic ticket or fail closed");
    if(a.op==="next")assert(same(t,s.phase==="terminal"&&s.inv<max?initial(s.epoch,s.inv+1):s),"monotonic invocation or fail closed");
    if(a.op==="restart")assert(same(t,s.phase==="terminal"&&s.epoch<max?initial(s.epoch+1,1):s),"monotonic incarnation or fail closed");
    if(a.op==="cancel"&&s.phase==="pending")assert(t.phase===s.phase&&t.resource===s.resource&&t.ticket===s.ticket&&same(t.done,s.done),"cancellation is not physical retirement");
    if(s.reason==="fault"&&s.epoch===t.epoch&&s.inv===t.inv)assert(t.reason==="fault","fault retained");
    if(a.op==="publish"&&s.phase==="drain")assert((t.phase==="terminal")===(s.done.length===order(s).length),"publish after inventory discharged");
  }
  const mutants=["ignore-epoch","ignore-invocation","ignore-resource","ignore-ticket","wrap-ticket","wrap-invocation","wrap-epoch","cancel-retires","double-release","early-publish"];
  const killed={}, queue=[{s:initial(),trace:[]}],seen=new Set([key(initial())]);let edges=0;
  for(let i=0;i<queue.length;i++){
    const {s,trace}=queue[i];
    for(const a of actions){
      const t=step(s,a);check(s,t,a);edges++;
      const k=key(t);if(!seen.has(k)){seen.add(k);queue.push({s:t,trace:[...trace,a]})}
      for(const m of mutants)if(!killed[m])try{check(s,step(s,a,m),a)}catch(e){killed[m]={property:e.message,trace:[...trace,a]}}
    }
  }
  assert(Object.keys(killed).length===mutants.length,"surviving mutation");
  // Independently drive reachable, actually issued stale callback identities.
  let s=initial();const go=(op,extra={})=>{const a={op,...extra},t=step(s,a);check(s,t,a);s=t};
  const current=()=>({epoch:s.epoch,inv:s.inv,resource:s.resource,ticket:s.ticket});
  const stale=(id,m)=>{assert(s.phase==="pending","replay setup");const a={op:"complete",...id};assert(same(step(s,a),s),"replay accepted");assert(!same(step(s,a,m),s),"replay mutation not exposed")};
  const finishInvocation=()=>{while(s.phase!=="terminal"){if(s.phase==="pending"){go("complete",current());go("resume")}else if(s.phase==="callback")go("finish");else if(s.phase==="drain"){if(s.done.length===order(s).length)go("publish");else go("start")}else throw Error("bad drain")}};
  go("begin:return");go("start");go("park");const first=current();go("complete",first);go("resume");go("park");stale(first,"ignore-ticket");go("complete",current());go("resume");go("park");assert(s.phase==="callback"&&s.ticket===2,"ticket exhaustion");go("finish");go("start");go("park");stale(first,"ignore-resource");go("cancel");finishInvocation();assert(!s.transferred,"cancelled escrow");
  go("next");go("begin:return");go("start");go("park");stale(first,"ignore-invocation");finishInvocation();go("next");assert(s.phase==="terminal"&&s.inv===2,"invocation exhaustion");
  go("restart");go("begin:return");go("start");go("park");stale(first,"ignore-epoch");finishInvocation();go("restart");assert(s.phase==="terminal"&&s.epoch===2,"incarnation exhaustion");
  return {scope:"MODEL_ONLY; bounded incarnations/invocations/tickets; no guest, scheduler, liveness or throwing cleanup claim",states:seen.size,edges,mutants:Object.keys(killed),realIssuedReplayWitnesses:4,exhaustionWitnesses:3};
}
console.log(JSON.stringify(verifyCleanupIdentityV2(), null, 2));
