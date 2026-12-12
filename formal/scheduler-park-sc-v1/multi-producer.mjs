// Bounded SC reference: two producers, repeated park/wake cycles, split publish/wake.
const RUNNING=0,PARKING=1,PARKED=2,RUNNABLE=3;
function require(condition,message){if(!condition)throw Error(message);}
function explore(limit, mutation='none'){
  // pc: poll, park CAS, commit CAS, recheck, sleeping. Pending wake is per producer.
  const initial=[0,RUNNING,0,0,0,0,0,0];
  const key=s=>s.join(',');
  const todo=[initial], parents=new Map([[key(initial),null]]);
  let transitions=0, drained=0, resumed=0, parks=0, maxQueue=0;
  function fail(reason,s){
    const trace=[];let k=key(s);
    while(parents.get(k)){const [parent,label]=parents.get(k);trace.push(label);k=parent;}
    return {reason,trace:trace.reverse(),states:parents.size,transitions};
  }
  for(let at=0;at<todo.length;at++){
    const s=todo[at], [pc,flag,q,consumed,a,b,pa,pb]=s;
    maxQueue=Math.max(maxQueue,q);
    if(q<0||consumed<0||a+b!==q+consumed)return fail('conservation',s);
    if(pc===4&&flag===PARKED&&q>0&&!pa&&!pb)return fail('lost-wake',s);
    const next=[];
    const move=(label,changes)=>{const t=s.slice();for(const [i,v] of changes)t[i]=v;next.push([label,t]);};
    for(let i=0;i<2;i++){
      const sent=s[4+i], pending=s[6+i];
      if(!pending&&sent<limit)move('publish'+i,[[2,q+1],[4+i,sent+1],[6+i,1]]);
      if(pending){
        const omit=(mutation==='omit-parked-wake'&&flag===PARKED)||
          (mutation==='omit-parking-and-recheck'&&flag===PARKING);
        move('wake'+i,[[6+i,0],[1,omit?flag:RUNNABLE]]);
      }
    }
    if(pc===0){
      if(flag===RUNNABLE)move('ack-wake',[[1,RUNNING]]);
      else if(flag===RUNNING&&q>0)move('consume',[[2,q-1],[3,consumed+(mutation==='drop-consumption'?0:1)]]);
      else if(flag===RUNNING)move('observe-empty',[[0,1]]);
    }else if(pc===1){
      if(flag===RUNNING||mutation==='overwrite-wake-and-recheck')move('park-cas',[[0,2],[1,PARKING]]);
      else move('park-cas-lost',[[0,0]]);
    }else if(pc===2){
      if(flag===PARKING){move('commit-park',[[0,3],[1,PARKED]]);parks++;}
      else move('commit-cas-lost',[[0,0]]);
    }else if(pc===3){
      const skip=mutation==='omit-parking-and-recheck'||mutation==='overwrite-wake-and-recheck';
      move('recheck',[[0,4],[1,flag===PARKED&&q>0&&!skip?RUNNABLE:flag]]);
    }else if(pc===4&&flag===RUNNABLE){move('resume',[[0,0],[1,RUNNING]]);resumed++;}
    if(next.length===0){
      if(a!==limit||b!==limit||pa||pb||q!==0||consumed!==2*limit||pc!==4||flag!==PARKED)
        return fail('unexpected-deadlock',s);
      drained++;
    }
    for(const [label,t] of next){
      transitions++;const k=key(t);
      if(!parents.has(k)){parents.set(k,[key(s),label]);todo.push(t);}
    }
  }
  return {states:parents.size,transitions,drained,resumed,parks,maxQueue};
}
let totalStates=0,totalTransitions=0;
for(let limit=1;limit<=3;limit++){
  const r=explore(limit);
  require(!r.reason,JSON.stringify(r));
  require(r.drained>0&&r.resumed>0&&r.parks>0&&r.maxQueue===2*limit,'vacuous census');
  totalStates+=r.states;totalTransitions+=r.transitions;
  console.log('PARK_CENSUS',limit,JSON.stringify(r));
}
for(const [mutant,reason] of [['omit-parked-wake','lost-wake'],['omit-parking-and-recheck','lost-wake'],['overwrite-wake-and-recheck','lost-wake'],['drop-consumption','conservation']]){
  const r=explore(2,mutant);
  require(r.reason===reason,mutant+': '+JSON.stringify(r));
  console.log('PARK_MUTANT_DETECTED',mutant,JSON.stringify(r));
}
console.log('PARK_SC_BOUNDED_PASS',totalStates,totalTransitions,'4 MUTANTS; NO RUNTIME REFINEMENT OR FAIRNESS CLAIM');
