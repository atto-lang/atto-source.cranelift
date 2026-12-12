// Bounded per-slot worker ticket lifecycle reference; not runtime refinement or liveness.
// Run: node formal/worker-slot-ticket-reference.mjs
function verify() {
  const check = (ok,msg) => { if (!ok) throw new Error(msg); };
  const bound=2, slots=3;
  const key=s=>JSON.stringify(s);
  const used=s=>s.filter(x=>x[0]!==0).length;
  function step(s,op,i,issuer,g,cap,mut) {
    const n=s.map(x=>x.slice()), [p,v]=s[i];
    if(op===0) {
      if(p===0 && (mut==='wrap'||v<bound) && (mut==='logical-cap'?s.filter(x=>x[0]===1).length:used(s))<cap)
        n[i]=[1,mut==='wrap'?(v+1)%(bound+1):v+1];
    } else if(p!==0 && (issuer===i||mut==='wrong-slot') && (g===v||mut==='stale-generation')) {
      if(op===1&&p===1)n[i]=[mut==='early-refund'?0:2,v];
      if(op===2)n[i]=[0,v];
    }
    return n;
  }
  function explore(cap,mut='') {
    const initial=Array.from({length:slots},()=>[0,0]), queue=[initial], seen=new Set([key(initial)]);
    const witnesses={crossSlot:0,stale:0,exhausted:0,cancel:0,exit:0,reuse:0};
    let transitions=0;
    for(let j=0;j<queue.length;j++){
      const s=queue[j];
      for(let i=0;i<slots;i++)for(let op=0;op<3;op++)for(let issuer=0;issuer<(op===0?1:slots);issuer++)for(let g=0;g<=(op===0?0:bound);g++){
        const [p,v]=s[i], n=step(s,op,i,issuer,g,cap,mut), changed=key(n)!==key(s);
        transitions++;
        check(used(n)<=cap,'physical capacity');
        check(n.every((x,k)=>x[1]>=s[k][1]&&x[1]<=bound),'generation monotonicity');
        check(n.every((x,k)=>k===i||key(x)===key(s[k])),'sibling unchanged');
        if(op!==0&&p!==0&&issuer!==i&&g===v){witnesses.crossSlot++;check(!changed,'cross-slot authority');}
        if(op!==0&&p!==0&&issuer===i&&g!==v){witnesses.stale++;check(!changed,'stale generation');}
        if(op===0&&p===0&&v===bound){witnesses.exhausted++;check(!changed,'generation exhausted');}
        const admitted=op===0?p===0&&v<bound&&used(s)<cap:issuer===i&&g===v&&(op===1?p===1:p!==0);
        check(changed===admitted,'exact admission');
        if(admitted){
          check(used(n)===used(s)+(op===0?1:op===2?-1:0),'physical credit accounting');
          check(n[i][0]===(op===0?1:op===1?2:0),'phase transition');
          check(n[i][1]===v+(op===0?1:0),'generation transition');
          if(op===1)witnesses.cancel++;if(op===2)witnesses.exit++;if(op===0&&v>0)witnesses.reuse++;
        }
        const k=key(n);if(!seen.has(k)){seen.add(k);queue.push(n);}
      }
    }
    return {cap,states:seen.size,transitions,witnesses};
  }
  const baseline=[0,1,2,3].map(c=>explore(c));
  const b=baseline[2].witnesses;check(Object.values(b).every(x=>x>0),'nonvacuity');
  const mutations={};
  for(const [m,reason] of [['wrong-slot','cross-slot authority'],['stale-generation','stale generation'],['early-refund','physical credit accounting'],['logical-cap','physical capacity'],['wrap','generation monotonicity']]){
    let caught='';try{explore(2,m);}catch(e){caught=e.message;}
    check(caught===reason,'mutation not detected as expected: '+m+' '+caught);mutations[m]=caught;
  }
  return {baseline,mutations,scope:'bounded reference model only; per-slot generation and authenticated slot identity assumed'};
}
console.log(JSON.stringify(verify()));
