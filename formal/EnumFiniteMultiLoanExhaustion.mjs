// Portable finite reference: 3 loan slots, 2 non-reused roots, epoch cap 2.
// Atomic transitions only; not production compiler, concurrency, or arbitrary-size refinement.
function verifyFiniteMultiLoan(){
  const slots=[0,1,2],roots=[0,1],gens=[1,2],cap=2;
  const initial={live:[true,true],slots:slots.map(()=>({root:-1,gen:0}))};
  const actions=[{op:"suspend"},...roots.map(root=>({op:"move",root})),...slots.flatMap(slot=>roots.map(root=>({op:"begin",slot,root}))),...slots.flatMap(slot=>roots.flatMap(root=>gens.flatMap(gen=>["read","end","take","escape"].map(op=>({op,slot,root,gen})))))];
  const mutants=["wrap","resetOnEnd","foreignSlot","staleEpoch","foreignRoot","moveBorrowed","releaseSibling","suspendLoan","takeLoan","escapeLoan"];
  const key=JSON.stringify;
  function candidate(s,a,m=""){
    const n={live:[...s.live],slots:s.slots.map(x=>({...x}))};
    const selected=n.slots[a.slot], active=n.slots.filter(x=>x.root>=0);
    const match=x=>x&&x.root>=0&&(m==="foreignRoot"||x.root===a.root)&&(m==="staleEpoch"||x.gen===a.gen);
    const authorized=m==="foreignSlot"?active.some(match):match(selected);
    switch(a.op){
      case "begin":
        if(selected.root>=0||!n.live[a.root]||(selected.gen===cap&&m!=="wrap"))return null;
        selected.root=a.root;selected.gen=selected.gen===cap?1:selected.gen+1;break;
      case "read":if(!authorized||!n.live[a.root])return null;break;
      case "end":
        if(!authorized)return null;
        selected.root=-1;
        if(m==="resetOnEnd")selected.gen=0;
        if(m==="releaseSibling")for(const slot of n.slots)slot.root=-1;
        break;
      case "move":
        if(!n.live[a.root]||(m!=="moveBorrowed"&&active.some(x=>x.root===a.root)))return null;
        n.live[a.root]=false;break;
      case "suspend":if(active.length&&m!=="suspendLoan")return null;break;
      case "take":if(m!=="takeLoan"||!authorized)return null;break;
      case "escape":if(m!=="escapeLoan"||!authorized)return null;break;
      default:throw Error("unknown action");
    }
    return n;
  }
  // Independent set-of-tickets and monotone issuance-frontier formulation.
  function oracle(s,a){
    const tickets=s.slots.flatMap((x,slot)=>x.root<0?[]:[`${slot}:${x.root}:${x.gen}`]);
    const token=`${a.slot}:${a.root}:${a.gen}`;
    if(a.op==="take"||a.op==="escape")return null;
    if(a.op==="read")return tickets.includes(token)&&s.live[a.root]?s:null;
    if(a.op==="suspend")return tickets.length===0?s:null;
    if(a.op==="move")return s.live[a.root]&&!tickets.some(t=>Number(t.split(":")[1])===a.root)?{...s,live:s.live.map((v,i)=>i===a.root?false:v)}:null;
    if(a.op==="end")return tickets.includes(token)?{...s,slots:s.slots.map((v,i)=>i===a.slot?{...v,root:-1}:v)}:null;
    if(a.op==="begin"){
      if(tickets.some(t=>Number(t.split(":")[0])===a.slot)||!s.live[a.root]||s.slots[a.slot].gen>=cap)return null;
      return {...s,slots:s.slots.map((v,i)=>i===a.slot?{root:a.root,gen:v.gen+1}:v)};
    }
    throw Error("unknown action");
  }
  const queue=[initial],seen=new Set([key(initial)]),kills=Object.fromEntries(mutants.map(m=>[m,0]));
  let edges=0,admitted=0,denied=0,exhausted=0,threeActive=0,crossSlotCollision=0,finalReads=0;
  for(let i=0;i<queue.length;i++){
    const s=queue[i],active=s.slots.filter(x=>x.root>=0);
    if(active.some(x=>!s.live[x.root]||x.gen<1||x.gen>cap))throw Error("active root invariant");
    if(active.length===3)threeActive++;
    if(active.some((x,j)=>active.slice(j+1).some(y=>y.root===x.root&&y.gen===x.gen)))crossSlotCollision++;
    for(const a of actions){
      const expected=oracle(s,a),actual=candidate(s,a);edges++;
      if(key(expected)!==key(actual))throw Error("transition disagreement "+key({s,a}));
      for(const m of mutants)if(key(candidate(s,a,m))!==key(expected))kills[m]++;
      if(a.op==="begin"&&s.live[a.root]&&s.slots[a.slot].root===-1&&s.slots[a.slot].gen===cap){exhausted++;if(actual!==null)throw Error("exhausted grant");}
      if(actual===null){denied++;continue;}
      admitted++;
      if(a.op==="read"&&a.gen===cap)finalReads++;
      if(actual.slots.some((x,j)=>x.gen<s.slots[j].gen))throw Error("epoch regressed");
      if(!seen.has(key(actual))){seen.add(key(actual));queue.push(actual);}
    }
  }
  if(!exhausted||!threeActive||!crossSlotCollision||!finalReads||Object.values(kills).some(x=>x===0))throw Error("coverage gap");
  return {states:queue.length,edges,admitted,denied,exhausted,threeActive,crossSlotCollision,finalReads,kills};
}
const result=verifyFiniteMultiLoan();
if(JSON.stringify(result)!=="{\"states\":620,\"edges\":35340,\"admitted\":3076,\"denied\":32264,\"exhausted\":444,\"threeActive\":80,\"crossSlotCollision\":128,\"finalReads\":444,\"kills\":{\"wrap\":444,\"resetOnEnd\":888,\"foreignSlot\":2736,\"staleEpoch\":1776,\"foreignRoot\":1476,\"moveBorrowed\":632,\"releaseSibling\":672,\"suspendLoan\":512,\"takeLoan\":888,\"escapeLoan\":888}}")throw Error('unexpected coverage');
console.log('ENUM_FINITE_MULTI_LOAN_PASS '+JSON.stringify(result));
