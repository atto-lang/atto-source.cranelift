// Independent bounded ordered-transfer reference; no concurrent runtime proof.
function verify(){
 const queues=[[]];for(let i=0;i<queues.length;i++)if(queues[i].length<2)for(let a=0;a<3;a++)if(!queues[i].includes(a))queues.push([...queues[i],a]);
 let cases=0,checks=0;const mutants={headSteal:0,prepend:0,stale:0,crossDomain:0};const check=b=>{checks++;if(!b)throw Error("invariant")};
 function step(q,from,to,actor,exact,mut="none"){
  const src=q[from],dst=q[to],pos=mut==="headSteal"?0:src.length-1;
  if(from===to||((from===2)!==(to===2))&&mut!=="crossDomain"||!exact&&mut!=="stale"||src[pos]!==actor||dst.length>=2)return q;
  return q.map((x,i)=>i===from?x.filter((_,j)=>j!==pos):i===to?mut==="prepend"?[actor,...x]:[...x,actor]:x);
 }
 for(const a of queues)for(const b of queues)for(const c of queues){
 const q=[a,b,c],flat=q.flat();if(new Set(flat).size!==flat.length)continue;
 for(let f=0;f<3;f++)for(let t=0;t<3;t++)for(let actor=0;actor<3;actor++)for(const exact of [false,true]){
 const r=step(q,f,t,actor,exact),accepted=r!==q;cases++;
 check(r.flat().slice().sort().join()===flat.slice().sort().join());
 check(r.every(x=>x.length<=2));
 check(!accepted||f!==t&&f<2&&t<2&&exact);
 check(!accepted||q[f].at(-1)===actor&&r[f].join()===q[f].slice(0,-1).join());
 check(!accepted||r[t].join()===[...q[t],actor].join());
 check(!accepted||r.every((x,i)=>i===f||i===t||x===q[i]));
 check(accepted===(f!==t&&f<2&&t<2&&exact&&q[f].at(-1)===actor&&q[t].length<2));
 for(const m of Object.keys(mutants))if(JSON.stringify(step(q,f,t,actor,exact,m))!==JSON.stringify(r))mutants[m]++;
 }}
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");return {scope:"SERIALIZED_ORDERED_TRANSFER_ONLY",cases,checks,mutants}
}
console.log(JSON.stringify(verify()));
