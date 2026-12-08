// Bounded executable reference: two slots, capacity 1 or 2, two generations and two receipt IDs per generation.
// Assumes atomic operations and authentic slot/generation/id tokens. No implementation, liveness, weak-memory or authentication proof.
// Run: node formal/two-slot-pin-receipts.mjs
function verifyTwoSlotReceipts() {
  const G=2,R=2;
  const initial=(cap)=>({cap,closed:false,used:0,slots:[{phase:0,g:0,next:0,mask:0},{phase:0,g:0,next:0,mask:0}]});
  const actions=[{op:"close"}];
  for(let slot=0;slot<2;slot++){
    for(const op of ["allocate","pin","retire","reclaim"])actions.push({op,slot});
    for(let tokenSlot=0;tokenSlot<2;tokenSlot++)for(let g=0;g<=G;g++)for(let id=0;id<=R;id++)actions.push({op:"release",slot,tokenSlot,g,id});
  }
  const key=JSON.stringify;
  const live=s=>s.phase===1||s.phase===2;
  function step(s,a,m){
    const t={...s,slots:s.slots.map(x=>({...x}))};
    if(a.op==="close"){t.closed=true;return t;}
    const x=s.slots[a.slot],y=t.slots[a.slot];
    switch(a.op){
      case "allocate":
        if(x.phase===0&&x.g<G&&(!s.closed||m==="closed_allocate")&&(s.used<s.cap||m==="over_capacity")){
          Object.assign(y,{phase:1,g:x.g+1,next:0,mask:0});t.used++;
        }break;
      case "pin":
        if((x.phase===1||m==="pin_retired"&&x.phase===2)&&!s.closed&&x.next<R){
          const id=m==="reuse_id"&&x.mask===0&&x.next>0?0:x.next;
          y.next=id+1;y.mask|=1<<id;
        }break;
      case "retire":
        if(x.phase===1){y.phase=2;if(m==="early_refund")t.used--;}break;
      case "release":
        if(live(x)&&(a.tokenSlot===a.slot||m==="cross_slot")&&(a.g===x.g||m==="stale_generation")&&a.id<R&&((x.mask&(1<<a.id))!==0||m==="replay"&&a.id<x.next)){
          y.mask&=~(1<<a.id);
          if(m==="peer_mutation")t.slots[1-a.slot].mask=1;
          if(m==="replay"&&(x.mask&(1<<a.id))===0)t.used--;
        }break;
      case "reclaim":
        if(x.phase===2&&(x.mask===0||m==="early_reclaim")){
          y.phase=x.g===G?3:0;y.mask=0;t.used--;
          if(m==="generation_reset")y.g=0;
        }break;
    }
    return t;
  }
  function check(s,a,t){
    if(t.used!==t.slots.filter(live).length||t.used<0||t.used>t.cap)return "capacity-conservation";
    if(s.closed&&!t.closed)return "close-sticky";
    for(let i=0;i<2;i++){
      const x=s.slots[i],y=t.slots[i];
      if(y.g<x.g||y.g>G)return "generation-monotonic";
      if(y.next<0||y.next>R||y.mask<0||y.mask>=1<<y.next)return "receipt-prefix";
      if(!live(y)&&y.mask!==0)return "reclaimed-pins";
      if(x.phase===3&&y.phase!==3)return "exhaustion-sticky";
      if(x.g===y.g&&y.next<x.next)return "receipt-id-monotonic";
      if(a.op!=="close"&&i!==a.slot&&key(x)!==key(y))return "peer-frame";
    }
    if(a.op==="close")return t.closed&&t.used===s.used&&key(s.slots)===key(t.slots)?null:"close-frame";
    const x=s.slots[a.slot],y=t.slots[a.slot];
    const permitted={
      allocate:x.phase===0&&x.g<G&&!s.closed&&s.used<s.cap,
      pin:x.phase===1&&!s.closed&&x.next<R,
      retire:x.phase===1,
      reclaim:x.phase===2&&x.mask===0,
      release:live(x)&&a.tokenSlot===a.slot&&a.g===x.g&&a.id<R&&(x.mask&(1<<a.id))!==0
    }[a.op];
    if(!permitted)return key(s)===key(t)?null:"denied-operation-stutter:"+a.op;
    const expected={...x};
    let delta=0;
    switch(a.op){
      case "allocate":Object.assign(expected,{phase:1,g:x.g+1,next:0,mask:0});delta=1;break;
      case "pin":expected.next++;expected.mask|=1<<x.next;break;
      case "retire":expected.phase=2;break;
      case "release":expected.mask=x.mask&~(1<<a.id);break;
      case "reclaim":expected.phase=x.g===G?3:0;delta=-1;break;
    }
    return key(y)===key(expected)&&t.used===s.used+delta&&t.closed===s.closed?null:"transition-contract:"+a.op;
  }
  function walk(cap,mut){
    const init=initial(cap),seen=new Set([key(init)]),q=[{s:init,trace:[]}],w=new Set();
    let transitions=0;
    for(let i=0;i<q.length;i++){
      const {s,trace}=q[i];
      for(const a of actions){
        const t=step(s,a,mut);transitions++;
        const bad=check(s,a,t);
        if(bad)return {states:seen.size,transitions,bad,trace:[...trace,a]};
        const x=s.slots[a.slot],y=t.slots[a.slot];
        if(a.op==="allocate"&&s.used===s.cap&&x.phase===0&&x.g<G&&!s.closed&&key(s)===key(t))w.add("capacity-denial");
        if(a.op==="release"&&x.mask&&a.tokenSlot!==a.slot&&a.g===x.g&&a.id<R&&(x.mask&(1<<a.id))&&key(s)===key(t))w.add("cross-slot-denial");
        if(a.op==="release"&&x.phase===2&&s.closed&&x.mask!==y.mask)w.add("closed-drain");
        if(a.op==="release"&&live(x)&&a.tokenSlot===a.slot&&a.g===x.g&&a.id<x.next&&!(x.mask&(1<<a.id))&&key(s)===key(t))w.add("duplicate-denial");
        if(a.op==="release"&&live(x)&&a.tokenSlot===a.slot&&a.g<x.g&&x.mask&(1<<a.id)&&key(s)===key(t))w.add("stale-denial");
        if(t.slots.some(z=>z.phase===3))w.add("exhaustion");
        if(t.slots.every(z=>live(z)))w.add("two-live-slots");
        if(a.op==="reclaim"&&x.phase===2&&x.mask===0&&t.used===s.used-1)w.add("refund-after-drain");
        const k=key(t);if(!seen.has(k)){seen.add(k);q.push({s:t,trace:[...trace,a]});}
      }
    }
    return {states:seen.size,transitions,witnesses:[...w].sort()};
  }
  const baseline=[1,2].map(cap=>({cap,...walk(cap,null)}));
  const expected=["capacity-denial","cross-slot-denial","closed-drain","duplicate-denial","stale-denial","exhaustion","refund-after-drain"];
  if(baseline.some(b=>b.bad)||expected.some(w=>!baseline[0].witnesses.includes(w))||!baseline[1].witnesses.includes("two-live-slots"))throw Error("baseline failed "+JSON.stringify(baseline));
  const names=["closed_allocate","over_capacity","pin_retired","reuse_id","early_refund","cross_slot","stale_generation","replay","peer_mutation","early_reclaim","generation_reset"];
  const detected=names.map(name=>({name,...walk(1,name)}));
  if(detected.some(d=>!d.bad))throw Error("undetected mutation "+JSON.stringify(detected));
  return {baseline,detected};
}
console.log(JSON.stringify(verifyTwoSlotReceipts(),null,2));
