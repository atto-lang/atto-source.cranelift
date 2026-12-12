// Two fresh producer generations, one publication slot, atomic capture+reservation.
// Trusted matching capture, no ID reuse, no liveness or Java memory-model claim.
function verify(){
 const initial={p:[0,0],receipt:[0,0],slot:-1,debt:0,terminal:false,retired:false};
 const ops=["publish","capture","finish","stop","retire"];
 const mutants=["captureWithoutDebt","forgetCapturedDebt","retireWithSlot","doubleReceipt","publishAfterStop","staleCapture"];
 const k=s=>JSON.stringify(s);
 function step(s,op,i,m=""){
  const t={...s,p:[...s.p],receipt:[...s.receipt]};
  if(op==="publish"&&s.p[i]===0&&s.slot===-1&&(!s.terminal||m==="publishAfterStop")){
    t.p[i]=1;t.slot=i;
  }
  if(op==="capture"&&s.slot!==-1&&(s.slot===i||m==="staleCapture")){
    const j=s.slot;t.p[j]=2;t.slot=-1;if(m!=="captureWithoutDebt")t.debt++;
    if(m==="forgetCapturedDebt")t.debt--;
  }
  if(op==="finish"){
    if(s.p[i]===2){t.p[i]=3;t.receipt[i]++;t.debt--;}
    else if(s.p[i]===3&&m==="doubleReceipt"){t.receipt[i]++;t.debt--;}
  }
  if(op==="stop")t.terminal=true;
  if(op==="retire"&&s.terminal&&(s.slot===-1||m==="retireWithSlot")&&s.debt===0)t.retired=true;
  return t;
 }
 function valid(s,t,op,i){
  if(t.debt!==t.p.filter(x=>x===2).length||t.debt<0)return false;
  if(t.p.filter(x=>x===1).length!==(t.slot===-1?0:1))return false;
  if(t.slot!==-1&&t.p[t.slot]!==1)return false;
  for(let j=0;j<2;j++){
    if(t.receipt[j]!==Number(t.p[j]===3)||t.receipt[j]<s.receipt[j]||t.p[j]<s.p[j])return false;
    if(i!==j&&t.p[j]!==s.p[j])return false;
    if(s.terminal&&s.p[j]===0&&t.p[j]!==0)return false;
  }
  if(s.terminal&&!t.terminal||s.retired&&!t.retired)return false;
  if(t.retired&&(!t.terminal||t.slot!==-1||t.debt!==0))return false;
  return true;
 }
 const q=[initial],seen=new Map([[k(initial),[]]]),witnesses={},coverage={twoCaptured:0,stoppedWhileCaptured:0,retired:0,slotReusedWhileRevokerBlocked:0};let edges=0,changed=0;
 for(let n=0;n<q.length;n++){
  const s=q[n],trace=seen.get(k(s));
  if(s.debt===2)coverage.twoCaptured++;
  if(s.terminal&&s.debt)coverage.stoppedWhileCaptured++;
  if(s.retired)coverage.retired++;
  if(s.debt&&s.slot!==-1)coverage.slotReusedWhileRevokerBlocked++;
  for(const op of ops)for(const i of [0,1]){
   const t=step(s,op,i);edges++;if(k(t)!==k(s))changed++;
   if(!valid(s,t,op,i))throw Error("invariant "+JSON.stringify({s,t,op,i}));
   if(!seen.has(k(t))){seen.set(k(t),[...trace,[op,i]]);q.push(t);}
   for(const m of mutants)if(!witnesses[m]&&!valid(s,step(s,op,i,m),op,i))witnesses[m]=[...trace,[op,i]];
  }
 }
 if(Object.keys(witnesses).length!==mutants.length||Object.values(coverage).some(x=>!x))throw Error("missing coverage");
 return {states:q.length,edges,changed,coverage,witnesses};
}
console.log(JSON.stringify(verify()));
