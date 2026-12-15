// Independent finite-state oracle. Each operation is atomic by assumption; no memory-order or actual scheduler proof.
// A fresh execution generation is issued on every claim, and the same generation fences the parked wake.
// Exhaustion denies new claims; production policy must separately handle retirement/progress.
function step(s,a,mut="correct"){
 let {phase,owner,gen,cancel}=s;
 if(a.op==="claim"&&phase==="ready"&&gen<3){return {phase:"running",owner:a.w,gen:gen+1,cancel:false}}
 if(a.op==="cancel"){if(phase==="running")return {...s,cancel:true};if(phase==="ready"||phase==="parked")return {...s,phase:"terminal"}}
 if(a.op==="wake"&&phase==="parked"&&(a.g===gen||mut==="staleWake"))return {...s,phase:"ready"};
 if((a.op==="park"||a.op==="finish")&&phase==="running"&&(owner===a.w||mut==="foreignOwner")&&(a.g===gen||mut==="staleLease")){
  return {...s,phase:a.op==="finish"||cancel&&mut!=="cancelPark"?"terminal":"parked",owner:-1,cancel:false}
 }
 return s
}
function verify(){
 const ops=[{op:"cancel"}];
 for(let w=0;w<2;w++){ops.push({op:"claim",w});for(let g=0;g<=3;g++)for(const op of ["park","finish"])ops.push({op,w,g})}
 for(let g=0;g<=3;g++)ops.push({op:"wake",g});
 const start={phase:"ready",owner:-1,gen:0,cancel:false},todo=[start],seen=new Set([JSON.stringify(start)]),mutants={staleWake:0,foreignOwner:0,staleLease:0,cancelPark:0};let transitions=0,checks=0;
 const check=(b)=>{checks++;if(!b)throw Error("invariant")};
 for(let i=0;i<todo.length;i++){const s=todo[i];for(const a of ops){const t=step(s,a);transitions++;
 check(t.phase==="running"?t.owner===0||t.owner===1:t.owner===-1);
 check(t.gen>=s.gen&&t.gen<=3);
 check(s.phase!=="terminal"||t===s);
 check(a.op!=="claim"||s.phase!=="running"||t===s);
 check(!(["park","finish"].includes(a.op)&&s.phase==="running"&&(a.w!==s.owner||a.g!==s.gen))||t===s);
 check(!(a.op==="wake"&&a.g!==s.gen)||t===s);
 check(!(s.cancel&&s.phase==="running"&&a.op==="park")||t===s||t.phase==="terminal");
 check(t.gen===s.gen||(a.op==="claim"&&s.phase==="ready"&&t.gen===s.gen+1));
 for(const m of Object.keys(mutants))if(JSON.stringify(step(s,a,m))!==JSON.stringify(t))mutants[m]++;
 const k=JSON.stringify(t);if(!seen.has(k)){seen.add(k);todo.push(t)}
 }}
 if(Object.values(mutants).some(n=>n===0))throw Error("mutant survived");
 return {scope:"SERIALIZED_ATOMIC_REFERENCE_ONLY",states:seen.size,transitions,checks,mutants};
}
console.log(JSON.stringify(verify()));
