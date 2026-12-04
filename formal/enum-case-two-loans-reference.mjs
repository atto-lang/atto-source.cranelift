// Finite abstract reference: two roots, two simultaneous immutable loan slots, two epochs per slot.
// Not a proof of Java compiler refinement, unbounded generations, or thread safety.
function verify(){
 const roots=[0,1], slots=[0,1], epochs=[1,2];
 const initial={live:[true,true],leases:[{root:-1,epoch:0},{root:-1,epoch:0}]};
 const actions=[...roots.map(root=>({op:"move",root})),{op:"suspend"},...slots.flatMap(slot=>roots.map(root=>({op:"begin",slot,root}))),...slots.flatMap(slot=>roots.flatMap(root=>epochs.flatMap(epoch=>["read","end","take","escape"].map(op=>({op,slot,root,epoch})))))];
 const key=s=>JSON.stringify(s);
 const mutants=["foreignRoot","staleEpoch","moveBorrowed","takeLoan","escapeLoan","suspendLoan","releaseSibling","singleLeaseOnly"];
 function candidate(s,a,m=""){
  const n={live:[...s.live],leases:s.leases.map(l=>({...l}))};
  const l=n.leases[a.slot], active=n.leases.filter(x=>x.root!==-1);
  const match=l&&l.root!==-1&&(m==="foreignRoot"||l.root===a.root)&&(m==="staleEpoch"||l.epoch===a.epoch);
  switch(a.op){
   case "begin":if(l.root!==-1||l.epoch===2||!n.live[a.root]||(m==="singleLeaseOnly"&&active.length))return null;l.root=a.root;l.epoch++;break;
   case "move":if(!n.live[a.root]||(m!=="moveBorrowed"&&active.some(x=>x.root===a.root)))return null;n.live[a.root]=false;break;
   case "suspend":if(active.length&&m!=="suspendLoan")return null;break;
   case "read":if(!match||!n.live[a.root])return null;break;
   case "end":if(!match)return null;l.root=-1;if(m==="releaseSibling")for(const x of n.leases)x.root=-1;break;
   case "take":if(!match||m!=="takeLoan")return null;break;
   case "escape":if(!match||m!=="escapeLoan")return null;break;
   default:throw Error("unknown action");
  }return n;
 }
 function oracle(s,a){
  const occupied=s.leases.map((x,i)=>({...x,slot:i})).filter(x=>x.root>=0);
  const token=occupied.some(x=>x.slot===a.slot&&x.root===a.root&&x.epoch===a.epoch);
  if(a.op==="take"||a.op==="escape")return null;
  if(a.op==="read")return token&&s.live[a.root]?s:null;
  if(a.op==="suspend")return occupied.length===0?s:null;
  if(a.op==="move")return s.live[a.root]&&!occupied.some(x=>x.root===a.root)?{...s,live:s.live.map((x,i)=>i===a.root?false:x)}:null;
  if(a.op==="end")return token?{...s,leases:s.leases.map((x,i)=>i===a.slot?{...x,root:-1}:x)}:null;
  if(a.op==="begin"){
   const old=s.leases[a.slot];return old.root===-1&&old.epoch<2&&s.live[a.root]?{...s,leases:s.leases.map((x,i)=>i===a.slot?{root:a.root,epoch:x.epoch+1}:x)}:null;
  }throw Error("unknown action");
 }
 const queue=[initial],seen=new Set([key(initial)]),kills=Object.fromEntries(mutants.map(m=>[m,0]));
 let edges=0,accepted=0,rejected=0,sameRoot=0,differentRoots=0;
 for(let i=0;i<queue.length;i++){
  const s=queue[i],live=s.leases.filter(x=>x.root>=0);
  if(live.some(x=>!s.live[x.root]||x.epoch===0))throw Error("loan root invariant");
  if(live.length===2){if(live[0].root===live[1].root)sameRoot++;else differentRoots++;}
  for(const a of actions){
   const expected=oracle(s,a),actual=candidate(s,a);edges++;
   if(key(expected)!==key(actual))throw Error("oracle mismatch "+key({s,a,expected,actual}));
   for(const m of mutants)if(key(candidate(s,a,m))!==key(expected))kills[m]++;
   if(actual===null){rejected++;continue;}accepted++;
   if(!seen.has(key(actual))){seen.add(key(actual));queue.push(actual);}
  }
 }
 if(!sameRoot||!differentRoots||Object.values(kills).some(n=>n===0))throw Error("coverage gap");
 return {states:queue.length,edges,accepted,rejected,sameRoot,differentRoots,kills};
}
const result=verify();
if(JSON.stringify(result)!=="{\"states\":108,\"edges\":4212,\"accepted\":392,\"rejected\":3820,\"sameRoot\":16,\"differentRoots\":8,\"kills\":{\"foreignRoot\":152,\"staleEpoch\":192,\"moveBorrowed\":80,\"takeLoan\":96,\"escapeLoan\":96,\"suspendLoan\":72,\"releaseSibling\":48,\"singleLeaseOnly\":48}}")throw Error('unexpected coverage');
console.log('ENUM_CASE_TWO_LOANS_MODEL_PASS '+JSON.stringify(result));
