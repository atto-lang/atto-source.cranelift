// Lock-acquisition abstraction: two actor locks then two lane locks, three finite operations.
// Atomic lock grant/release, no scheduler fairness or production source correspondence proof.
function verify(){
 const plans=[[0,2],[1,3],[0,2,3],[1,2,3],[0,1,2,3]];
 function explore(ps){
  const initial=ps.map(()=>0),q=[initial],seen=new Set([initial.join(",")]);let transitions=0,deadlocks=0;
  for(let i=0;i<q.length;i++){
   const s=q[i],held=new Set();for(let t=0;t<ps.length;t++)if(s[t]<=ps[t].length)for(let j=0;j<s[t];j++){if(held.has(ps[t][j]))throw Error("duplicate lock");held.add(ps[t][j]);}
   let progress=false,finished=true;
   for(let t=0;t<ps.length;t++){const pc=s[t],p=ps[t];if(pc>p.length)continue;finished=false;if(pc<p.length&&held.has(p[pc]))continue;progress=true;const n=s.slice();n[t]++;transitions++;const k=n.join(",");if(!seen.has(k)){seen.add(k);q.push(n)}}
   if(!finished&&!progress)deadlocks++;
  }
  return {states:seen.size,transitions,deadlocks};
 }
 let configurations=0,states=0,transitions=0;
 for(const a of plans)for(const b of plans)for(const c of plans){const r=explore([a,b,c]);configurations++;states+=r.states;transitions+=r.transitions;if(r.deadlocks)throw Error("deadlock")}
 const mutant=explore([[0,2,3],[1,3,2]]);
 if(!mutant.deadlocks)throw Error("inverted order survived");
 return {scope:"BOUNDED_LOCK_PROTOCOL_ONLY",configurations,states,transitions,deadlocks:0,invertedOrderDeadlocks:mutant.deadlocks};
}
console.log(JSON.stringify(verify()));
