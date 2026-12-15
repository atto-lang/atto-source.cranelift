// Bounded product of two independent Counter actors; reference only.
// Atomic steps abstract mailbox delivery, checked update, STOP and generation reuse.
// Does not prove production scheduling, Java memory ordering or guest lowering.
import assert from 'node:assert/strict';
const initial = () => ({generation:0,total:0,stopped:false});
const actions = [];
for (const actor of [0,1]) {
  actions.push({actor,kind:'restart'});
  for (const generation of [0,1]) for (const delta of [-2,-1,0,1,2,4])
    actions.push({actor,kind:'deliver',generation,delta});
}
// Small signed interval [-4,4] exposes overflow and STOP in short traces.
// A successful delivery emits exactly one detached scalar before STOP.
function step(state, action, mutant='') {
  const next = state.map(x=>({...x}));
  const a = next[action.actor];
  if (action.kind==='restart') {
    if (!a.stopped || a.generation===1) return {next,output:null};
    Object.assign(a,{generation:1,total:0,stopped:false});
    return {next,output:null};
  }
  if ((a.stopped&&mutant!=='ignoreStop') ||
      (a.generation!==action.generation&&mutant!=='ignoreGeneration')) return {next,output:null};
  const sum=a.total+action.delta;
  if (sum < -4 || sum > 4) {
    if (mutant==='overflowWrite') a.total=sum;
    a.stopped=true;
    return {next,output:null};
  }
  a.total=sum;
  if (mutant==='crossActorWrite') next[1-action.actor].total=sum;
  if (action.delta===4) a.stopped=true;
  return {next,output:{actor:mutant==='wrongDestination'?1-action.actor:action.actor,generation:a.generation,value:sum}};
}
// Independent per-actor truth table: generation, live flag, bounded value.
function localOracle(a,action) {
  if (action.kind==='restart') return a.stopped&&a.generation===0
    ? {state:{generation:1,total:0,stopped:false},value:null} : {state:a,value:null};
  const allowed=!a.stopped&&action.generation===a.generation;
  if (!allowed) return {state:a,value:null};
  const reachable=[];
  for(let v=-4;v<=4;v++) if(v-a.total===action.delta) reachable.push(v);
  if (!reachable.length) return {state:{...a,stopped:true},value:null};
  return {state:{...a,total:reachable[0],stopped:action.delta===4},value:reachable[0]};
}
function oracle(state,action) {
  const p=localOracle(state[action.actor],action);
  return {next:state.map((a,i)=>i===action.actor?p.state:a),output:p.value===null?null:{actor:action.actor,generation:p.state.generation,value:p.value}};
}
const key=JSON.stringify;
const mutants=Object.fromEntries(['ignoreStop','ignoreGeneration','overflowWrite','crossActorWrite','wrongDestination'].map(m=>[m,0]));
const start=[initial(),initial()];
const queue=[start],seen=new Set([key(start)]);
let transitions=0,commutations=0,staleRejects=0,restarts=0;
for(let i=0;i<queue.length;i++) {
  const s=queue[i];
  for(const a of actions) {
    const ref=oracle(s,a),got=step(s,a);
    assert.deepEqual(got,ref);
    assert.deepEqual(got.next[1-a.actor],s[1-a.actor]);
    transitions++;
    if(a.kind==='deliver'&&a.generation!==s[a.actor].generation) {assert.equal(got.output,null);staleRejects++;}
    if(a.kind==='restart'&&got.next[a.actor].generation!==s[a.actor].generation) restarts++;
    for(const m of Object.keys(mutants)) if(key(step(s,a,m))!==key(ref)) mutants[m]++;
    const k=key(got.next);if(!seen.has(k)){seen.add(k);queue.push(got.next);}
    // Independent actor operations commute in state and per-actor output.
    if(a.actor===0) for(const b of actions.filter(x=>x.actor===1)) {
      const ab=step(got.next,b),firstB=step(s,b),ba=step(firstB.next,a);
      assert.deepEqual(ab.next,ba.next);
      assert.deepEqual(got.output,ba.output);
      assert.deepEqual(ab.output,firstB.output);
      commutations++;
    }
  }
}
assert.ok(staleRejects>0&&restarts>0&&Object.values(mutants).every(n=>n>0));
console.log(JSON.stringify({states:seen.size,transitions,commutations,staleRejects,restarts,mutants,scope:'complete reachable finite two-actor product; not production refinement'}));
