// Independent reference for bounded advisory probe batches and revalidated transfer.
// Four abstract lanes in a 3+1 domain configuration, not physical placement or concurrency proof.
function verify(){
 const domains=[0,0,0,1], permutations=a=>a.length===0?[[]]:a.flatMap((v,i)=>permutations(a.filter((_,j)=>i!==j)).map(x=>[v,...x]));
 const kinds=["empty","ready","staleGeneration","changedTail","exhausted"];
 function attempt(kind,from,to,space,mut){
  if(kind==="empty"||kind==="staleGeneration"&&mut!=="stale"||kind==="changedTail"&&mut!=="tail"||kind==="exhausted"&&mut!=="budget"||domains[from]!==domains[to]&&mut!=="domain"||space===0&&mut!=="capacity")return false;
  return true;
 }
 function choose(order,states,to,space,soft,budget,mut="none"){
  if(!soft)return -1;
  for(const from of order.slice(0,budget))if(attempt(states[from],from,to,space,mut))return from;
  return -1;
 }
 let cases=0,checks=0;const mutants={stale:0,tail:0,budget:0,domain:0,capacity:0};const check=x=>{checks++;if(!x)throw Error("invariant")};
 for(let to=0;to<4;to++){const peers=[0,1,2,3].filter(x=>x!==to);
 for(const order of permutations(peers))for(const a of kinds)for(const b of kinds)for(const c of kinds){
  const states=Array(4).fill("empty");[a,b,c].forEach((x,i)=>states[peers[i]]=x);
  for(let space=0;space<=2;space++)for(let budget=0;budget<=3;budget++)for(const soft of [false,true]){
   const selected=choose(order,states,to,space,soft,budget);cases++;
   const eligible=order.slice(0,budget).filter(i=>domains[i]===domains[to]&&states[i]==="ready");
   const expected=soft&&space>0&&eligible.length?eligible[0]:-1;
   check(selected===expected);check(selected===-1||selected!==to&&domains[selected]===domains[to]);check(selected===-1||states[selected]==="ready");
   check(selected===-1||space>0);check(selected===-1||soft&&order.indexOf(selected)<budget);
   for(const m of Object.keys(mutants))if(choose(order,states,to,space,soft,budget,m)!==selected)mutants[m]++;
  }
 }}
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"SERIALIZED_ADVISORY_PROBE_REFERENCE_ONLY",cases,checks,mutants}
}
console.log(JSON.stringify(verify()));
