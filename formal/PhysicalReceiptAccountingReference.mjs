// Bounded abstract receipt accounting; no JVM memory model or liveness claim.
// Two admitted receipts, each completion succeeds or fails. Atomic lock
// operations abstract the callback removal and retirement snapshot.
function verify(mode) {
  const initial={retired:false,published:false,stage:[0,0],failed:[0,0],owner:[0,0],count:[0,0]};
  // stage 0 pending, 1 completed, 2 callback delivered.
  // owner 0 active registry, 1 removed by callback, 2 retirement snapshot.
  const seen=new Set(), queue=[initial]; let edges=0,terminal=0,violations=0;
  const key=s=>JSON.stringify(s);
  function add(s){const k=key(s);if(!seen.has(k)){seen.add(k);queue.push(s);}}
  seen.add(key(initial));
  for(let at=0;at<queue.length;at++){
    const s=queue[at], next=[];
    const copy=()=>structuredClone(s);
    if(s.published){
      terminal++;
      if(s.stage.some(x=>x===0)||s.count.some((x,i)=>x!==s.failed[i])) violations++;
    }
    for(let i=0;i<2;i++){
      if(s.stage[i]===0) for(const failure of [0,1]){
        const t=copy();t.stage[i]=1;t.failed[i]=failure;next.push(t);
      }
      if(s.stage[i]===1){
        const t=copy();t.stage[i]=2;
        if(t.owner[i]===0){t.owner[i]=1;if(mode!=="drop-early")t.count[i]+=t.failed[i];}
        else if(t.owner[i]===2&&mode==="double-count")t.count[i]+=t.failed[i];
        next.push(t);
      }
    }
    if(!s.retired){
      const t=copy();t.retired=true;
      for(let i=0;i<2;i++)if(t.owner[i]===0)t.owner[i]=2;
      next.push(t);
    }
    if(s.retired&&!s.published&&(mode==="early-publish"||s.stage.every((x,i)=>s.owner[i]!==2||x!==0))){
      const t=copy();t.published=true;
      for(let i=0;i<2;i++)if(t.owner[i]===2)t.count[i]+=t.failed[i];
      next.push(t);
    }
    if(next.length===0&&!s.published)violations++;
    edges+=next.length;for(const t of next)add(t);
  }
  return {states:seen.size,edges,terminal,violations};
}
const baseline=verify("none");
if(baseline.terminal===0||baseline.violations!==0)throw Error(JSON.stringify(baseline));
const mutations=Object.fromEntries(["drop-early","double-count","early-publish"].map(m=>[m,verify(m)]));
for(const [m,v] of Object.entries(mutations))if(v.violations===0)throw Error("undetected "+m);
console.log(JSON.stringify({scope:"two receipts; atomic accounting only",baseline,mutations}));
