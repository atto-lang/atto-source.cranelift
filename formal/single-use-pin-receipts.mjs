// Abstract bounded model, not a production runtime or authentication proof.
// Run: node formal/single-use-pin-receipts.mjs
// Assumes authentic generation/id tokens, atomic transitions, one slot; no liveness or memory-order claim.
function verifyContinuationReceipts() {
  // Finite abstract single-slot ledger, three generations and two receipts per generation.
  const MAX_G=3, MAX_R=2;
  const initial={phase:0,g:0,issued:0,active:0,count:0,closed:false};
  const acts=[{op:"allocate"},{op:"pin"},{op:"retire"},{op:"reclaim"},{op:"close"}];
  for(let g=0;g<=MAX_G;g++) for(let id=0;id<=MAX_R;id++) acts.push({op:"release",g,id});
  const key=s=>JSON.stringify(s);
  const pop=x=>(x&1)+((x>>1)&1);
  function transition(s,a,m) {
    const t={...s};
    switch(a.op) {
      case "allocate":
        if(s.phase===0 && (!s.closed||m==="allocate_closed") && s.g<MAX_G) Object.assign(t,{phase:1,g:s.g+1,issued:0,active:0,count:0});
        break;
      case "pin":
        if((s.phase===1||(m==="pin_retired"&&s.phase===2)) && s.issued<MAX_R && !s.closed) {
          const id=m==="reuse_id"&&s.issued>0&&s.active===0?0:s.issued;
          t.issued=id+1;t.active|=1<<id;t.count++;
        } break;
      case "retire": if(s.phase===1)t.phase=2;break;
      case "release":
        if((s.phase===1||s.phase===2)&&(a.g===s.g||m==="stale_generation")&&a.id<MAX_R&&((s.active&(1<<a.id))!==0||(m==="replay"&&a.id<s.issued)||(m==="unissued"&&a.id>=s.issued))){
          t.active&=~(1<<a.id);t.count--;
        }break;
      case "reclaim":
        if(s.phase===2&&(s.count===0||m==="early_reclaim")){
          t.phase=s.g===MAX_G?3:0;
          if(m==="reset_generation")t.g=0;
          t.active=0;t.count=0;
        }break;
      case "close":t.closed=true;break;
    }
    return t;
  }
  function check(s,a,t) {
    if(t.count!==pop(t.active)||t.count<0||t.count>MAX_R)return "pin-accounting";
    if(t.issued<0||t.issued>MAX_R||(t.active>>t.issued)!==0)return "issued-prefix";
    if(t.g<0||t.g>MAX_G||t.g<s.g)return "generation-monotonic";
    if((t.phase===0||t.phase===3)&&t.count!==0)return "reclaimed-pins";
    if(s.closed&&!t.closed)return "closure-sticky";
    if(t.g!==s.g&&(a.op!=="allocate"||s.phase!==0||s.closed||t.g!==s.g+1))return "allocation-guard";
    if(s.phase===3&&t.phase!==3)return "exhaustion-sticky";
    if(t.g===s.g&&t.issued<s.issued)return "receipt-id-monotonic";
    if(a.op==="pin"){
      const allowed=s.phase===1&&!s.closed&&s.issued<MAX_R;
      if(allowed?(t.issued!==s.issued+1||t.active!==(s.active|(1<<s.issued))||t.count!==s.count+1):key(s)!==key(t))return "pin-guard";
    }
    if(a.op==="release"){
      const allowed=(s.phase===1||s.phase===2)&&a.g===s.g&&a.id<MAX_R&&((s.active&(1<<a.id))!==0);
      if(allowed?(t.count!==s.count-1||t.active!==(s.active&~(1<<a.id))||t.issued!==s.issued):key(s)!==key(t))return "release-guard";
    }
    if(a.op==="reclaim"){
      const allowed=s.phase===2&&s.count===0;
      if(allowed?(t.phase!==(s.g===MAX_G?3:0)||t.g!==s.g):key(s)!==key(t))return "reclaim-guard";
    }
    return null;
  }
  function walk(mutant) {
    const seen=new Set([key(initial)]), q=[{s:initial,trace:[]}];
    let transitions=0;
    const witnesses=new Set();
    for(let i=0;i<q.length;i++){
      const {s,trace}=q[i];
      for(const a of acts){
        const t=transition(s,a,mutant);transitions++;
        const bad=check(s,a,t);
        if(bad)return {states:seen.size,transitions,bad,trace:[...trace,a]};
        if(a.op==="release"&&s.phase===2&&s.closed&&t.count===s.count-1)witnesses.add("closed-drain");
        if(a.op==="release"&&s.issued>0&&a.g===s.g&&a.id<s.issued&&(s.active&(1<<a.id))===0&&key(s)===key(t))witnesses.add("replay-denied");
        if(a.op==="release"&&s.g>1&&s.active!==0&&a.g===s.g-1&&key(s)===key(t))witnesses.add("stale-denied");
        if(a.op==="pin"&&s.issued===1&&s.count===0&&t.issued===2)witnesses.add("distinct-receipt-after-release");
        if(t.phase===3)witnesses.add("generation-exhausted");
        const k=key(t);if(!seen.has(k)){seen.add(k);q.push({s:t,trace:[...trace,a]});}
      }
    }
    return {states:seen.size,transitions,witnesses:[...witnesses].sort()};
  }
  const baseline=walk(null);
  if(baseline.bad||baseline.witnesses.length!==5)throw Error("baseline failed: "+JSON.stringify(baseline));
  const mutants=["allocate_closed","pin_retired","reuse_id","stale_generation","replay","unissued","early_reclaim","reset_generation"];
  const detected=mutants.map(name=>({name,...walk(name)}));
  if(detected.some(x=>!x.bad))throw Error("undetected mutant: "+JSON.stringify(detected));
  return {baseline,detected};
}
console.log(JSON.stringify(verifyContinuationReceipts(), null, 2));
