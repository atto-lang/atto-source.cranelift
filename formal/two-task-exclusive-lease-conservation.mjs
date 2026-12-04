// Two bounded tasks, one exclusive lease, independent physical receipts.
// Atomic reference only; no implementation refinement, memory-ordering or liveness claim.
import assert from 'node:assert/strict';
function explore(mode) {
  const initial={owner:-1,free:1,tasks:[{phase:"ready",cancel:false,held:false,released:false,receipt:false,done:false},{phase:"ready",cancel:false,held:false,released:false,receipt:false,done:false}]};
  const q=[[initial,[]]],seen=new Set([JSON.stringify(initial)]);let edges=0,violations=0,first=null;const witnesses=new Set();
  for(let k=0;k<q.length;k++){
    const [s,trace]=q[k],next=[];
    const add=(i,name,patch,global={})=>{const tasks=s.tasks.map((t,j)=>j===i?{...t,...patch}:t);next.push([`${i}:${name}`,{...s,...global,tasks}]);};
    for(let i=0;i<2;i++){
      const t=s.tasks[i];
      if(t.phase==="ready"&&!t.cancel)add(i,"start",{phase:"running"});
      if(t.phase!=="retired"&&!t.cancel)add(i,"request-cancel",{cancel:true});
      if(t.phase==="running"&&!t.cancel&&!t.held&&!t.released&&s.free===1)add(i,"acquire",{held:true},{owner:i,free:0});
      if(t.cancel&&t.phase!=="retired")add(i,"physical-exit",{phase:"retired"});
      if(t.held&&!t.released&&(t.phase==="retired"||mode==="early-release"))add(i,"release",{held:false,released:true},{owner:-1,free:1});
      if(t.phase==="retired"&&!t.receipt)add(i,"receipt",{receipt:true});
      if(t.phase==="retired"&&!t.done&&(!t.held||mode==="done-with-lease")&&(t.receipt||mode==="done-without-receipt"))add(i,"done",{done:true});
      if(mode==="stale-release"&&t.released&&s.owner>=0&&s.owner!==i)add(i,"duplicate-old-release",{},{owner:-1,free:1});
      if(mode==="cross-task-cancel"&&t.cancel&&!s.tasks[1-i].cancel)add(1-i,"foreign-cancel",{cancel:true,phase:"retired"});
    }
    const errs=[];
    const holders=s.tasks.flatMap((t,i)=>t.held?[i]:[]);
    if(holders.length+s.free!==1||s.free<0||s.free>1||s.owner!==(holders.length===1?holders[0]:-1))errs.push("exclusive lease conservation");
    for(const [i,t] of s.tasks.entries()){
      if(t.released&&t.phase!=="retired")errs.push("lease released before physical exit");
      if(t.done&&(t.held||!t.receipt||t.phase!=="retired"))errs.push("done before settlement");
    }
    if(mode==="cross-task-cancel"&&trace.some(x=>x.includes("foreign-cancel")))errs.push("foreign cancellation");
    if(s.tasks.every(t=>t.done))witnesses.add(s.tasks.map(t=>t.released?"owned":"unowned").join("/"));
    if(errs.length){violations++;if(!first)first={trace,errors:errs};}
    for(const [action,t] of next){edges++;const key=JSON.stringify(t);if(!seen.has(key)){seen.add(key);q.push([t,[...trace,action]]);}}
  }
  return {mode,states:seen.size,edges,violations,terminalPatterns:witnesses.size,first};
}
const results=["reference","early-release","done-with-lease","done-without-receipt","stale-release"].map(explore);
assert.equal(results[0].violations,0);
assert.equal(results[0].terminalPatterns,4);
for(const r of results.slice(1))assert.ok(r.violations>0,r.mode);
console.log("TWO_TASK_LEASE_CONSERVATION_PASS",JSON.stringify(results));
