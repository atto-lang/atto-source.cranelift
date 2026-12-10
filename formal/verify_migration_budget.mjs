// Two lanes in one domain; two actors; generation bound 3; transfer cap 2.
// Claim collapses physical completion into idle for this budget-only reference.
function verify(){
 const cap=2,limit=2,actors=2,genMax=3;
 const initial={actors:Array.from({length:actors},()=>({g:0,l:-1,m:0,p:"idle"})),q:[[],[]]};
 function step(s,op,id,g,l,mut="none"){
  const a=s.actors[id],n={actors:s.actors.map(x=>({...x})),q:s.q.map(x=>[...x])},b=n.actors[id];
  if(op==="enqueue"&&a.p==="idle"&&a.g<genMax&&s.q[l].length<cap){Object.assign(b,{g:a.g+1,l,m:0,p:"ready"});n.q[l].push(id);return n}
  if(a.g!==g||a.p!=="ready")return s;
  if(op==="steal"&&a.l!==l&&s.q[a.l].at(-1)===id&&s.q[l].length<cap&&(a.m<limit||mut==="unbounded")){
   n.q[a.l].pop();n.q[l].push(id);b.l=l;b.m=mut==="resetOnTransfer"?0:a.m+1;return n;
  }
  if(op==="cancel"){n.q[a.l].splice(n.q[a.l].indexOf(id),1);b.p="idle";b.l=-1;return n}
  if(op==="claim"&&a.l===l&&s.q[l][0]===id){n.q[l].shift();b.p="idle";b.l=-1;return n}
  if(op==="steal"&&mut==="spendOnReject"&&a.m<limit){b.m++;return n}
  return s;
 }
 let transitions=0,checks=0;const mutants={unbounded:0,resetOnTransfer:0,spendOnReject:0};
 const work=[initial],seen=new Set([JSON.stringify(initial)]);const check=x=>{checks++;if(!x)throw Error("invariant")};
 for(let k=0;k<work.length;k++){const s=work[k];for(const op of ["enqueue","steal","cancel","claim"])for(let id=0;id<actors;id++)for(let g=0;g<=genMax;g++)for(let l=0;l<2;l++){
  const n=step(s,op,id,g,l),a=s.actors[id],b=n.actors[id];transitions++;
  check(n.actors.every(x=>x.m>=0&&x.m<=limit));
  check(n.q.every(q=>q.length<=cap)&&new Set(n.q.flat()).size===n.q.flat().length);
  check(n.actors.every((x,i)=>x.p==="ready"?n.q[x.l].includes(i):!n.q.flat().includes(i)));
  check(n===s||b.g===a.g||op==="enqueue"&&b.g===a.g+1&&b.m===0);
  check(n===s||op!=="steal"||b.g===a.g&&b.m===a.m+1&&b.l!==a.l);
  check(n===s||op==="enqueue"||g===a.g);
  check(n===s||JSON.stringify(n.actors[1-id])===JSON.stringify(s.actors[1-id]));
  for(const m of Object.keys(mutants))if(JSON.stringify(step(s,op,id,g,l,m))!==JSON.stringify(n))mutants[m]++;
  const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);work.push(n);}
 }}
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"SERIALIZED_MIGRATION_BUDGET_REFERENCE_ONLY",states:seen.size,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
