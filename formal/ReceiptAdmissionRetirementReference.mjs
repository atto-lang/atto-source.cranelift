// Bounded reference, three independently admitted receipts, atomic registry/snapshot operations.
// Not a production refinement, weak-memory, or general liveness proof.
function explore(mode) {
  const n=3, initial={closed:false,published:false,late:false,stage:[0,0,0],owner:[0,0,0],count:[0,0,0]};
  const key=s=>JSON.stringify(s), queue=[{s:initial,parent:-1,event:"initial"}], seen=new Set([key(initial)]);
  let edges=0,stutters=0,publishedStates=0,dead=0;
  function invariant(s) {
    if(s.late)return "admission after retirement";
    if(s.published&&!s.closed)return "publication without retirement";
    for(let i=0;i<n;i++){
      const phase=s.stage[i],owner=s.owner[i],count=s.count[i],failed=phase===3||phase===5;
      if(phase===0&&(owner!==0||count!==0))return "unadmitted receipt accounted";
      if(phase!==0&&s.closed&&owner===0)return "snapshot lost admitted receipt";
      if(s.published&&phase===1)return "publication before completion";
      const want=failed&&(owner===1||(owner===2&&s.published))?1:0;
      if(count!==want)return "incorrect failure accounting";
    }
    return null;
  }
  function trace(at,evt){const events=[evt];while(at>=0){events.push(queue[at].event);at=queue[at].parent;}return events.reverse();}
  for(let at=0;at<queue.length;at++){
    const {s}=queue[at];if(s.published)publishedStates++;
    const next=[],add=(event,change)=>{const t=JSON.parse(key(s));change(t);next.push([event,t]);};
    for(let i=0;i<n;i++){
      const phase=s.stage[i];
      if(phase===0&&(!s.closed||mode==="late-admit"))add(`admit ${i}`,t=>{t.stage[i]=1;t.late=t.closed;});
      if(phase===1)for(const fail of [false,true])add(`complete ${i} ${fail?"failure":"success"}`,t=>{t.stage[i]=fail?3:2;});
      if(phase===2||phase===3)add(`callback ${i}`,t=>{
        t.stage[i]+=2;
        if(t.owner[i]===0){t.owner[i]=1;if(phase===3&&mode!=="drop-early")t.count[i]++;}
        else if(t.owner[i]===2&&phase===3&&mode==="snapshot-double")t.count[i]++;
      });
      if(phase===4||phase===5)add(`duplicate callback ${i}`,t=>{if(phase===5&&mode==="duplicate-count")t.count[i]++;});
    }
    if(!s.closed)add("retire",t=>{t.closed=true;for(let i=0;i<n;i++)if(t.stage[i]!==0&&t.owner[i]===0&&!(mode==="lost-snapshot"&&i===0))t.owner[i]=2;});
    if(s.closed&&!s.published&&(mode==="early-publish"||s.stage.every(p=>p!==1)))add("publish",t=>{t.published=true;for(let i=0;i<n;i++)if(t.owner[i]===2&&(t.stage[i]===3||t.stage[i]===5))t.count[i]++;});
    let progress=0;
    for(const [event,t] of next){
      edges++;const bad=invariant(t);if(bad)return {violation:bad,witness:trace(at,event)};
      const k=key(t);if(k===key(s)){stutters++;continue;}progress++;
      if(!seen.has(k)){seen.add(k);queue.push({s:t,parent:at,event});}
    }
    if(progress===0&&!s.published)dead++;
  }
  return {states:seen.size,edges,stutters,publishedStates,dead};
}
const expected={"states":1071,"edges":3733,"stutters":1572,"publishedStates":343,"dead":0};
const baseline=explore("baseline");
if(JSON.stringify(baseline)!==JSON.stringify(expected))throw Error("baseline census mismatch: "+JSON.stringify(baseline));
const modes={"late-admit":"admission after retirement","drop-early":"incorrect failure accounting","snapshot-double":"incorrect failure accounting","duplicate-count":"incorrect failure accounting","lost-snapshot":"snapshot lost admitted receipt","early-publish":"publication before completion"};
const mutations=Object.fromEntries(Object.keys(modes).map(m=>[m,explore(m)]));
for(const [m,v] of Object.entries(modes))if(mutations[m].violation!==v||!mutations[m].witness?.length)throw Error("missing intended counterexample: "+m);
console.log(JSON.stringify({scope:"three receipts; atomic admission and retirement",baseline,mutations}));
