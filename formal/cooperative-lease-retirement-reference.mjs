// Portable bounded model of cooperative cancellation and physical lease/receipt settlement.
// Abstract atomic steps; not a scheduler implementation, memory-model or liveness proof.
import assert from 'node:assert/strict';
function explore(mode) {
  const initial={phase:"running",requested:"",first:"",result:"pending",lease:"pending",receipt:"pending",done:"pending",reported:""};
  const q=[[initial,[]]], seen=new Set([JSON.stringify(initial)]), witnesses=new Set();let edges=0,bad=0,first=null;
  for(let i=0;i<q.length;i++){
    const [s,trace]=q[i], next=[];
    const add=(action,change)=>next.push([action,{...s,...change}]);
    if(s.phase==="running") add("resume-boundary",{phase:"suspended"});
    if(s.done==="pending"&&!s.requested) for(const reason of ["owner","second"]) add("request-"+reason,{requested:reason,first:reason});
    if(s.requested&&s.done==="pending"&&mode==="overwrite-reason"&&s.requested===s.first) add("replace-cancellation-reason",{requested:s.first==="owner"?"second":"owner"});
    if(s.requested&&s.result==="pending"&&(s.phase!=="running"||mode==="publish-in-resume"))add("publish-cancelled",{result:"cancelled"});
    if(s.requested&&s.phase==="suspended")add("physical-turn-exit",{phase:"retired"});
    if(s.requested&&s.lease==="pending"&&(s.phase==="retired"||mode==="release-in-resume"))for(const outcome of ["ok","failed"])add("lease-"+outcome,{lease:outcome});
    if(s.phase==="retired"&&s.receipt==="pending")for(const outcome of ["ok","failed"])add("receipt-"+outcome,{receipt:outcome});
    if(s.done==="pending"&&s.result==="cancelled"&&s.phase==="retired"&&s.lease!=="pending"&&(s.receipt!=="pending"||mode==="done-before-receipt")){
      const failed=s.lease==="failed"||s.receipt==="failed";
      add("publish-physical-done",{done:failed&&mode!=="hide-cleanup-failure"?"failed":"cancelled",reported:s.requested});
    }
    const errors=[];
    if(s.result==="cancelled"&&s.phase==="running")errors.push("cancellation published inside guest resume");
    if(s.lease!=="pending"&&s.phase!=="retired")errors.push("lease released before physical retirement");
    if(s.requested!==s.first)errors.push("first cancellation reason overwritten");
    if(s.done!=="pending"){
      if(s.receipt==="pending"||s.lease==="pending"||s.phase!=="retired")errors.push("done before physical settlement");
      if((s.lease==="failed"||s.receipt==="failed")&&s.done!=="failed")errors.push("cleanup failure hidden");
      if(s.reported!==s.first)errors.push("authentic cancellation lost");
      witnesses.add(`${s.first}/${s.lease}/${s.receipt}/${s.done}`);
    }
    if(errors.length){bad++;if(!first)first={trace,errors};}
    for(const [action,t] of next){edges++;const k=JSON.stringify(t);if(!seen.has(k)){seen.add(k);q.push([t,[...trace,action]])}}
  }
  return {mode,states:seen.size,edges,violations:bad,witnesses:witnesses.size,first};
}
const results=["reference","publish-in-resume","release-in-resume","overwrite-reason","done-before-receipt","hide-cleanup-failure"].map(explore);
assert.equal(results[0].violations,0);
assert.equal(results[0].witnesses,8);
for(const r of results.slice(1))assert.ok(r.violations>0,r.mode);
console.log("COOPERATIVE_LEASE_RETIREMENT_REFERENCE_PASS",JSON.stringify(results));
