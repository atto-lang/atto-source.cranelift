// Three timed tasks; two shared workers; atomic winner handoff to host finalizer.
// No scheduling fairness, loser arbitration, implementation or memory model claim.
function verify(){
 const initial=Array.from({length:3},()=>({phase:0,debt:0,worker:0,physical:0,notified:0,permit:1}));
 // 0 active; 1 terminal timer won; 2 finalizer blocked; 3 revoked; 4 physical receipt.
 const ops=["expire","begin","return","retire","notify","refund"];
 const mutants=["timerBlocks","noReservation","earlyPhysical","earlyRefund","duplicateRefund"];
 const key=s=>JSON.stringify(s);
 const used=s=>s.reduce((n,t)=>n+t.worker,0);
 function step(s,i,op,m=""){
  const a=s[i],t={...a},v=s.slice();
  if(op==="expire"&&a.phase===0&&used(s)<2){t.phase=1;t.debt=m==="noReservation"?0:1;t.worker=m==="timerBlocks"?1:0;}
  if(op==="begin"&&a.phase===1)t.phase=2;
  if(op==="return"&&a.phase===2){t.phase=3;t.worker=0;}
  if(op==="retire"&&(a.phase===3||(m==="earlyPhysical"&&a.phase===2))){t.phase=4;t.debt=0;t.physical=1;}
  if(op==="notify"&&a.physical&&!a.notified)t.notified=1;
  if(op==="refund"&&a.permit===1&&((a.physical&&a.notified)||(m==="earlyRefund"&&a.physical)))t.permit=0;
  else if(op==="refund"&&a.permit===0&&m==="duplicateRefund")t.permit=-1;
  v[i]=t;return v;
 }
 function invariant(s){
  return s.every(a=>a.worker===0&&a.debt===Number(a.phase>=1&&a.phase<=3)&&a.physical===Number(a.phase===4)&&a.notified<=a.physical&&(a.permit===0||a.permit===1)&&(!a.permit?(a.physical&&a.notified):true));
 }
 const q=[initial],seen=new Map([[key(initial),[]]]),witnesses={},cover={twoBlockedThirdActive:0,thirdExpiresWhileBlocked:0,allRefunded:0};let edges=0,changes=0;
 for(let n=0;n<q.length;n++){
  const s=q[n],tr=seen.get(key(s));
  if(s[0].phase===2&&s[1].phase===2&&s[2].phase===0){cover.twoBlockedThirdActive++;if(step(s,2,"expire")[2].phase===1)cover.thirdExpiresWhileBlocked++;}
  if(s.every(a=>a.permit===0))cover.allRefunded++;
  for(let i=0;i<3;i++)for(const op of ops){
   const t=step(s,i,op),id=key(t);edges++;if(id!==key(s))changes++;
   if(!invariant(t))throw Error("invariant");
   if(!seen.has(id)){seen.set(id,[...tr,[i,op]]);q.push(t);}
   for(const m of mutants)if(!witnesses[m]){
    const u=step(s,i,op,m);
    if(!invariant(u)||m==="earlyPhysical"&&s[i].phase===2&&u[i].physical)witnesses[m]=[...tr,[i,op]];
   }
  }
 }
 if(Object.keys(witnesses).length!==mutants.length||Object.values(cover).some(x=>!x))throw Error("missing coverage");
 // Explicit negative progress witness: two blocking revokers consume both workers.
 let bad=step(initial,0,"expire","timerBlocks");bad=step(bad,0,"begin","timerBlocks");bad=step(bad,1,"expire","timerBlocks");bad=step(bad,1,"begin","timerBlocks");
 if(step(bad,2,"expire","timerBlocks")[2].phase!==0)throw Error("missing starvation witness");
 return {states:q.length,edges,changes,cover,witnesses,blockedTimerWitness:true};
}
console.log(JSON.stringify(verify()));
