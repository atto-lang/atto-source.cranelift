function verify(){
 const init={terminal:0,failed:0,queued:0,live:0,revokers:0,callback:0,notification:1,published:0,registered:1,quarantined:0,retired:0,admitted:0,receipts:0};
 const ops=["admit","claim","finish","discard","reserveRevoker","finishRevoker","cancel","failCleanup","beginCallback","finishCallback","failCallback","publish","notify","quarantine"];
 const mutants=["ignoreQueue","ignoreLive","ignoreRevoker","ignoreCallback","ignoreNotification","releaseFailed"];
 const key=s=>JSON.stringify(s);
 const debt=s=>s.queued+s.live+s.revokers;
 const quiet=s=>!s.registered&&!s.notification;
 function step(s,op,m=""){
  const t={...s};
  switch(op){
   case "admit":if(!s.terminal&&s.admitted<3){t.queued++;t.admitted++;}break;
   case "claim":if(s.queued&&!s.live){t.queued--;t.live++;}break;
   case "finish":if(s.live){t.live--;t.receipts++;}break;
   case "discard":if(s.queued){t.queued--;t.receipts++;}break;
   case "reserveRevoker":if(!s.terminal&&s.revokers<2){t.revokers++;}break;
   case "finishRevoker":if(s.revokers)t.revokers--;break;
   case "cancel":t.terminal=1;break;
   case "failCleanup":if(s.registered&&!s.retired){t.terminal=1;t.failed=1;}break;
   case "beginCallback":if(s.registered&&s.terminal&&(!s.failed||m==="releaseFailed")&&!debt(s)&&!s.callback&&!s.retired)t.callback=1;break;
   case "finishCallback":if(s.callback&&!s.failed){t.callback=0;t.retired=1;t.registered=0;}break;
   case "failCallback":if(s.callback){t.callback=0;t.failed=1;t.terminal=1;}break;
   case "publish":if(s.terminal&&!s.published&&!s.live&&!s.callback&&(s.failed||s.retired))t.published=1;break;
   case "notify":if(s.published&&s.notification)t.notification=0;break;
   case "quarantine":if(s.registered&&s.terminal&&s.failed&&(!s.queued||m==="ignoreQueue")&&(!s.live||m==="ignoreLive")&&(!s.revokers||m==="ignoreRevoker")&&(!s.callback||m==="ignoreCallback")){t.registered=0;t.quarantined=1;}break;
  }
  return t;
 }
 function invariant(s,m=""){
  if(s.admitted!==s.queued+s.live+s.receipts||s.queued<0||s.live<0||s.live>1||s.revokers<0)return false;
  if(!s.registered&&(debt(s)||s.callback))return false;
  if(s.quarantined&&(!s.failed||!s.terminal||s.retired||s.registered))return false;
  if(s.retired&&(!s.terminal||s.failed||s.registered))return false;
  if(s.callback&&s.failed&&m==="releaseFailed")return false;
  if((m==="ignoreNotification"?!s.registered:quiet(s))&&(debt(s)||s.callback||s.notification))return false;
  return true;
 }
 const q=[init],seen=new Map([[key(init),[]]]),witnesses={},coverage={logicalFailureBeforeDebt:0,quarantine:0,cleanRetire:0,notifyAfterQuarantine:0};
 let edges=0,changes=0;
 for(let k=0;k<q.length;k++){
  const s=q[k],trace=seen.get(key(s));
  if(!invariant(s))throw Error("invalid reached state "+key(s));
  if(s.published&&s.failed&&debt(s))coverage.logicalFailureBeforeDebt++;
  if(s.quarantined)coverage.quarantine++;
  if(s.retired)coverage.cleanRetire++;
  if(s.quarantined&&s.notification)coverage.notifyAfterQuarantine++;
  for(const op of ops){const t=step(s,op),id=key(t);edges++;if(id!==key(s))changes++;if(!invariant(t))throw Error("invalid edge "+op+" "+id);if(!seen.has(id)){seen.set(id,[...trace,op]);q.push(t);}
   for(const m of mutants)if(!witnesses[m]){const u=step(s,op,m);if(!invariant(u,m))witnesses[m]=[...trace,op];}
  }
 }
 if(Object.keys(witnesses).length!==mutants.length||Object.values(coverage).some(n=>!n))throw Error("missing coverage "+JSON.stringify({witnesses,coverage}));
 return {states:q.length,edges,changes,coverage,witnesses};
}
console.log(JSON.stringify(verify()));
