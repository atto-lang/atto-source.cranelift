// Portable bounded carrier task and permit conservation; two workers, three tasks, two queue permits.
// Abstract atomic state transitions, one stop drain cursor, no startup failure or Java memory-model refinement.
function verifyMultiCarrier(){
  // Atomic abstract transitions. Two workers, three unique submissions, two permits.
  // A worker may claim once after STOP iff it checked RUN/GRACE beforehand.
  const init={mode:0,phase:0,workers:[0,0],permits:2,tasks:Array.from({length:3},()=>[0,0,0,0])};
  const actions=[["grace"],["stop"],["advance"],...[0,1].flatMap(w=>[["check",w],["miss",w],["exit",w],["handoff",w]]),...[0,1,2].flatMap(i=>[["submit",i,1],["submit",i,2],["submit",i,3],["reject",i],["claim",0,i],["claim",1,i],["finish",i],["drain",i]])];
  const copy=s=>({mode:s.mode,phase:s.phase,workers:s.workers.slice(),permits:s.permits,tasks:s.tasks.map(t=>t.slice())});
  const queued=t=>t[0]>=1&&t[0]<=3;
  const claimed=t=>t[0]===4||t[0]===5;
  const hasClaim=(s,w)=>s.tasks.some(t=>t[0]===4+w);
  const key=JSON.stringify;
  function step(s,a,m=""){
    const [op,x,y]=a,n=copy(s);let t=n.tasks[x];
    if(op==="grace"){if(s.mode!==0)return null;n.mode=1;}
    else if(op==="stop"){if(s.mode===2)return null;n.mode=2;n.phase=1;}
    else if(op==="submit"){
      if(t[0]!==0||s.permits===0||(s.mode!==0&&m!=="latePublication")||(y>1&&s.workers[y-2]===2))return null;
      t[0]=y;t[1]=1;n.permits--;
    }else if(op==="reject"){
      if(t[0]!==0||(s.mode===0&&s.permits>0))return null;t[0]=8;
    }else if(op==="check"){
      if(s.mode===2||s.workers[x]!==0||hasClaim(s,x))return null;n.workers[x]=1;
    }else if(op==="miss"){
      if(s.workers[x]!==1)return null;n.workers[x]=0;
    }else if(op==="claim"){
      t=n.tasks[y];
      if(!queued(t)||hasClaim(s,x)||(s.workers[x]!==1&&!(m==="uncheckedStopClaim"&&s.mode===2&&s.workers[x]===0)))return null;
      t[0]=4+x;n.workers[x]=0;if(m!=="claimPermitLeak")n.permits++;
    }else if(op==="finish"){
      if(!claimed(t))return null;t[0]=6;t[2]++;
    }else if(op==="exit"){
      if(s.workers[x]===2||hasClaim(s,x)||(s.mode===0)||(s.mode===1&&s.tasks.some(queued)))return null;
      n.workers[x]=2;
      if(m==="discardLocal"&&s.mode===2)for(const q of n.tasks)if(q[0]===2+x){q[0]=9;n.permits++;}
    }else if(op==="handoff"){
      if(s.workers[x]===2||s.workers[1-x]===2||hasClaim(s,x)||!s.tasks.some(q=>q[0]===2+x)||(s.mode===2&&m!=="handoffAfterStop"))return null;
      n.workers[x]=2;
      for(const q of n.tasks)if(q[0]===2+x)q[0]=1;
    }else if(op==="drain"){
      if(s.mode!==2||s.phase>3||(t[0]!==s.phase&&!(m==="drainClaimed"&&claimed(t))))return null;
      t[0]=7;t[3]+=m==="duplicateDrain"?2:1;n.permits++;
    }else if(op==="advance"){
      if(s.mode!==2||s.phase>3||(s.tasks.some(t=>t[0]===s.phase)&&m!=="earlyDrainAdvance"))return null;n.phase++;
    }else throw Error(op);
    return n;
  }
  function invariant(s){
    const queue=s.tasks.filter(queued).length;
    if(s.permits!==2-queue||s.permits<0||s.permits>2)return "queue permit conservation";
    if(s.mode===2&&s.tasks.some(t=>queued(t)&&t[0]<s.phase))return "publication behind drain cursor";
    for(let w=0;w<2;w++){
      if(s.tasks.filter(t=>t[0]===4+w).length>1)return "two claims per worker";
      if(hasClaim(s,w)&&s.workers[w]!==0)return "claimed worker checked/exited";
    }
    for(const t of s.tasks){
      if(t[1]!==Number(queued(t)||claimed(t))+t[2]+t[3])return "task identity conservation";
      if(t[2]!==Number(t[0]===6)||t[3]!==Number(t[0]===7))return "duplicate or missing terminal identity";
    }
    if(s.workers.every(w=>w===2)&&((s.mode===2&&s.phase===4)||s.mode===1)){
      if(s.tasks.some(t=>t[1]!==t[2]+t[3]))return "nonterminal task at completed shutdown";
    }
    return "";
  }
  function violation(s,a,t){
    return invariant(t)||(a[0]==="submit"&&s.mode!==0?"late admission":"")||(a[0]==="claim"&&s.workers[a[1]]!==1?"claim lacks precheck":"");
  }
  const q=[init],seen=new Set([key(init)]);
  const mutants={discardLocal:null,latePublication:null,uncheckedStopClaim:null,claimPermitLeak:null,handoffAfterStop:null,drainClaimed:null,duplicateDrain:null,earlyDrainAdvance:null};
  const covers={full:false,graceComplete:false,stopComplete:false,claimAfterStop:false,localAfterExit:false,bothClaimed:false,handoff:false,capacityReject:false};
  let checks=0,admitted=0;
  for(let j=0;j<q.length;j++){
    const s=q[j],err=invariant(s);if(err)throw Error(err+" "+key(s));
    if(s.permits===0)covers.full=true;
    if(s.mode===1&&s.workers.every(w=>w===2))covers.graceComplete=true;
    if(s.mode===2&&s.phase===4&&s.workers.every(w=>w===2))covers.stopComplete=true;
    if(s.mode===2&&s.tasks.some(t=>queued(t)&&t[0]>1&&s.workers[t[0]-2]===2))covers.localAfterExit=true;
    if(hasClaim(s,0)&&hasClaim(s,1))covers.bothClaimed=true;
    for(const a of actions){
      checks++;
      const t=step(s,a);
      if(t){
        admitted++;
        const why=violation(s,a,t);if(why)throw Error(why+" "+key({s,a,t}));
        if(a[0]==="claim"&&s.mode===2)covers.claimAfterStop=true;
        if(a[0]==="handoff")covers.handoff=true;
        if(a[0]==="reject"&&s.mode===0&&s.permits===0)covers.capacityReject=true;
        const k=key(t);if(!seen.has(k)){seen.add(k);q.push(t);}
      }
      for(const m of Object.keys(mutants)){
        if(mutants[m])continue;
        const bad=step(s,a,m);
        if(bad){const reason=violation(s,a,bad);if(reason)mutants[m]={reason,action:a};}
      }
    }
  }
  if(!Object.values(covers).every(Boolean)||Object.values(mutants).some(v=>!v))throw Error("missing coverage "+key({covers,mutants}));
  return {states:q.length,checks,admitted,denied:checks-admitted,covers,mutants};
}
const receipt=verifyMultiCarrier();
if(JSON.stringify(receipt)!=="{\"states\":11469,\"checks\":401415,\"admitted\":48800,\"denied\":352615,\"covers\":{\"full\":true,\"graceComplete\":true,\"stopComplete\":true,\"claimAfterStop\":true,\"localAfterExit\":true,\"bothClaimed\":true,\"handoff\":true,\"capacityReject\":true},\"mutants\":{\"discardLocal\":{\"reason\":\"task identity conservation\",\"action\":[\"exit\",0]},\"latePublication\":{\"reason\":\"late admission\",\"action\":[\"submit\",0,1]},\"uncheckedStopClaim\":{\"reason\":\"claim lacks precheck\",\"action\":[\"claim\",0,0]},\"claimPermitLeak\":{\"reason\":\"queue permit conservation\",\"action\":[\"claim\",0,0]},\"handoffAfterStop\":{\"reason\":\"publication behind drain cursor\",\"action\":[\"handoff\",0]},\"drainClaimed\":{\"reason\":\"queue permit conservation\",\"action\":[\"drain\",0]},\"duplicateDrain\":{\"reason\":\"task identity conservation\",\"action\":[\"drain\",0]},\"earlyDrainAdvance\":{\"reason\":\"publication behind drain cursor\",\"action\":[\"advance\"]}}}")throw Error('coverage or mutation witnesses changed');
console.log('MULTI_CARRIER_DRAIN_MODEL_PASS '+JSON.stringify(receipt));
