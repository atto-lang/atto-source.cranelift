// Abstract domain snapshot/reuse state space and lock rank graph; not a C++/Rust refinement proof.
function verify(){
  // A caller snapshots generation/domain, then waits for that domain gate.
  // A competing actor may retire and be reused in another domain before revalidation.
  const initial={g:1,d:0,live:true,pc:0,snapG:0,snapD:0,accepted:false,bad:false};
  function run(mut){
    const seen=new Set([JSON.stringify(initial)]),q=[initial];let edges=0,bad=0,accepted=0;
    for(let k=0;k<q.length;k++){
      const s=q[k],next=[];
      if(s.pc===0)next.push({...s,pc:1,snapG:s.g,snapD:s.d});
      if(s.pc===1) {
        const ok=s.live&&(mut==="noGeneration"||s.g===s.snapG);
        next.push({...s,pc:2,accepted:ok,bad:ok&&(s.g!==s.snapG||s.d!==s.snapD)});
      }
      if(s.live)next.push({...s,live:false});
      else if(s.g<3)for(let d=0;d<2;d++)next.push({...s,g:s.g+1,d,live:true});
      if(s.bad)bad++;
      if(s.accepted)accepted++;
      for(const n of next){edges++;const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);q.push(n)}}
    }
    return {states:seen.size,edges,bad,accepted};
  }
  const good=run("none"),mutant=run("noGeneration");
  if(good.bad!==0||!good.accepted||!mutant.bad)throw Error("snapshot fencing");
  // Check lock rank graph for allowed simultaneously-held dependencies.
  // Domain 0 precedes 1 only in whole-table snapshot; either domain precedes
  // cursor, slot, then inner actor, then inner lanes. Initial slot snapshot is released.
  const edges=[[0,1],[0,2],[1,2],[0,3],[1,3],[2,3],[3,4],[4,5],[4,6],[5,6]];
  const ordered=edges.every(([a,b])=>a<b);if(!ordered)throw Error("lock rank");
  return {scope:"ABSTRACT_DOMAIN_SNAPSHOT_AND_LOCK_RANK",good,mutant,rankEdges:edges.length}
}
console.log(JSON.stringify(verify()));
