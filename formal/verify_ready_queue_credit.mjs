// Bounded independent model: two actors, one physical queue credit, generations 0..2.
// Operations atomic by assumption. No actual runtime, memory ordering, fairness or queue delivery proof.
function advance(s,op,i,t,mut="none"){
 const a=s.actors[i],same=t===a.gen,other=s.actors[1-i],used=s.actors.filter(x=>x.slot).length;
 let n=null;
 if(op==="reserve"&&same&&a.phase==="ready"&&(!a.slot||mut==="doubleReserve")&&used<1)n={...a,slot:"reserved"};
 if(op==="publish"&&(same||mut==="stalePublish")&&a.phase==="ready"&&a.slot==="reserved")n={...a,slot:"published"};
 if(op==="claim"&&same&&a.phase==="ready"&&(a.slot==="published"||mut==="claimReserved"&&a.slot==="reserved")&&a.gen<2)n={phase:"running",gen:a.gen+1,slot:null};
 if(op==="yield"&&same&&a.phase==="running")n={...a,phase:"ready"};
 if(op==="cancel"&&same&&a.phase==="ready")n={...a,phase:"terminal",slot:a.slot==="published"&&mut!=="earlyCredit"?"tombstone":null};
 if(op==="drain"&&same&&a.phase==="terminal"&&a.slot==="tombstone")n={...a,slot:null};
 if(!n||JSON.stringify(n)===JSON.stringify(a))return s;
 return {actors:i===0?[n,other]:[other,n]};
}
function verify(){
 const start={actors:Array.from({length:2},()=>({phase:"ready",gen:0,slot:null}))},q=[start],seen=new Set([JSON.stringify(start)]);
 let transitions=0,checks=0;const mutants={stalePublish:0,claimReserved:0,earlyCredit:0};
 const check=b=>{checks++;if(!b)throw Error("invariant");};
 for(let k=0;k<q.length;k++){const s=q[k];for(const op of ["reserve","publish","claim","yield","cancel","drain"])for(let i=0;i<2;i++)for(let t=0;t<=2;t++){
 const n=advance(s,op,i,t),a=s.actors[i],b=n.actors[i];transitions++;
 check(n.actors.filter(x=>x.slot).length<=1);
 check(n.actors.every(x=>x.slot===null||x.phase==="ready"&&["reserved","published"].includes(x.slot)||x.phase==="terminal"&&x.slot==="tombstone"));
 check(n.actors[1-i]===s.actors[1-i]);
 check(t===a.gen||n===s);
 check(b.gen>=a.gen&&b.gen<=2);
 check(a.phase!=="terminal"||b.phase==="terminal");
 check(!(op==="claim"&&n!==s)||a.slot==="published"&&b.phase==="running"&&b.slot===null&&b.gen===a.gen+1);
 check(!(op==="cancel"&&n!==s&&a.slot==="published")||b.slot==="tombstone");
 check(!(op==="publish"&&n!==s)||a.slot==="reserved"&&b.slot==="published");
 check(!(op==="reserve"&&s.actors.some(x=>x.slot))||n===s);
 for(const m of Object.keys(mutants))if(JSON.stringify(advance(s,op,i,t,m))!==JSON.stringify(n))mutants[m]++;
 const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);q.push(n);}
 }}
 if(Object.values(mutants).some(x=>x===0))throw Error("mutant escaped");
 return {scope:"SERIALIZED_QUEUE_REFERENCE_ONLY",states:seen.size,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
