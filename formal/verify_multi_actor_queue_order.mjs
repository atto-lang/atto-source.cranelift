// Bounded serialized permutations; no concurrent implementation equivalence claim.
function verify(){
 const perms=a=>a.length===0?[[]]:a.flatMap((x,i)=>perms(a.filter((_,j)=>i!==j)).map(p=>[x,...p]));
 const orders=perms([0,1,2,3]);
 function run(initial,calls,order,mut="none"){
  const q=initial.map(x=>x.slice()), running=[-1,-1,-1], moved=[0,0,0],results=Array(4).fill(false);
  for(const k of order){const [op,a,l,exact]=calls[k];if(!exact&&mut!=="stale")continue;const src=q.findIndex(x=>x.includes(a));if(src<0)continue;const s=q[src],d=q[1-src];
   if(op==="move"){if(src!==l||s.at(-1)!==a&&mut!=="head"||d.length===2&&mut!=="capacity"||moved[a]===2)continue;s.splice(s.indexOf(a),1);if(mut==="prepend")d.unshift(a);else d.push(a);moved[a]++}
   else if(op==="claim"){if(src!==l||s[0]!==a)continue;s.shift();running[a]=src}
   else s.splice(s.indexOf(a),1);
   results[k]=true;
  }
  return {q,running,results}
 }
 let cases=0,checks=0;const mutants={stale:0,head:0,capacity:0,prepend:0};const check=v=>{checks++;if(!v)throw Error("invariant")};
 for(const ids of perms([0,1,2]))for(let h=0;h<2;h++)for(let a=0;a<3;a++)for(let b=0;b<3;b++)for(let c=0;c<3;c++)for(let mask=0;mask<4;mask++){
  const q=[[],[]];q[h]=ids.slice(0,2);q[1-h]=ids.slice(2);const calls=[["move",a,h,true],["move",ids[2],1-h,!(mask&1)],["claim",b,h,!(mask&2)],["cancel",c,0,true]];
  for(const order of orders){const r=run(q,calls,order);cases++;
   const flat=r.q.flat(),active=r.running.map((x,i)=>x>=0?i:-1).filter(x=>x>=0);
   check(r.q.every(x=>x.length<=2));
   check(new Set([...flat,...active]).size===flat.length+active.length);
   check(!r.results[1]||calls[1][3]);check(!r.results[2]||calls[2][3]);
   check(flat.length+active.length===3-(r.results[3]?1:0));
   for(const m of Object.keys(mutants))if(JSON.stringify(run(q,calls,order,m))!==JSON.stringify(r))mutants[m]++;
  }
 }
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"SERIALIZED_MULTI_ACTOR_ORDER_REFERENCE",cases,checks,mutants}
}
console.log(JSON.stringify(verify()));
