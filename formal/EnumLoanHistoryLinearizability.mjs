// Bounded two-client history linearizability reference, not a runtime refinement proof.
// Sequential consistency; one root, two slots, epoch cap two, one operation per client.
function verifyConcurrentLoanHistory(){
  // Each client performs one operation, split into invocation, lock, decision,
  // commit/unlock, and response. All interleavings are explored.
  // One root, two slots, finite epoch limit two, sequentially consistent model.
  const limit=2;
  const operations=[{kind:"move"},{kind:"suspend"},...[0,1].flatMap(slot=>[{kind:"grant",slot},...[1,2].flatMap(gen=>[{kind:"read",slot,gen},{kind:"release",slot,gen}])])];
  const initial=[];
  for(const live of [true,false]){
    const variants=[{gen:0,active:false},{gen:1,active:false},{gen:2,active:false},...(live?[{gen:1,active:true},{gen:2,active:true}]:[])];
    for(const a of variants)for(const b of variants)initial.push({live,slots:[a,b]});
  }
  const key=JSON.stringify;
  const copy=t=>({live:t.live,slots:t.slots.map(s=>({...s}))});
  // Independent sequential specification uses the set of outstanding tickets.
  function oracle(t,o){
    const tickets=t.slots.flatMap((s,i)=>s.active?[`${i}:${s.gen}`]:[]);
    const n=copy(t), token=`${o.slot}:${o.gen}`;
    if(o.kind==="grant"){
      const s=t.slots[o.slot];
      if(!t.live||s.gen>=limit||tickets.some(x=>x.startsWith(o.slot+":")))return [n,0];
      n.slots[o.slot]={gen:s.gen+1,active:true};return [n,s.gen+1];
    }
    if(o.kind==="read")return [n,Number(t.live&&tickets.includes(token))];
    if(o.kind==="release"){
      if(!t.live||!tickets.includes(token))return [n,0];
      n.slots[o.slot].active=false;return [n,1];
    }
    if(o.kind==="move"){
      if(!t.live||tickets.length!==0)return [n,0];
      n.live=false;return [n,1];
    }
    if(o.kind==="suspend")return [n,Number(tickets.length===0)];
    throw Error("unknown operation");
  }
  // Candidate uses separate admission and commit phases, protected by a lock.
  // A mutation can unlock before commit, omit the global scan, accept a stale
  // ticket, wrap a generation, or accidentally release the other slot.
  function decide(t,o,m){
    const s=t.slots[o.slot];
    switch(o.kind){
      case "grant":return t.live&&!s.active&&(s.gen<limit||m==="wrap")?(s.gen===limit?1:s.gen+1):0;
      case "read":case "release":return Number(t.live&&s.active&&(s.gen===o.gen||m==="stale"));
      case "move":return Number(t.live&&(m==="omitGlobalScan"||t.slots.every(x=>!x.active)));
      case "suspend":return Number(t.slots.every(x=>!x.active));
    }
    throw Error("unknown operation");
  }
  function commit(t,o,result,m){
    const n=copy(t);if(!result)return n;
    if(o.kind==="grant")n.slots[o.slot]={gen:result,active:true};
    if(o.kind==="release"){n.slots[o.slot].active=false;if(m==="releaseSibling")n.slots[1-o.slot].active=false;}
    if(o.kind==="move")n.live=false;
    return n;
  }
  function check(t,ops,m){
    let histories=0,bad=0,overlap=0,example=null;
    function walk(table,pc,lock,results,firstBeforeSecond,secondBeforeFirst,trace){
      if(pc[0]===5&&pc[1]===5){
        histories++;if(!firstBeforeSecond&&!secondBeforeFirst)overlap++;
        function matches(i,j){
          const [a,ra]=oracle(t,ops[i]),[b,rb]=oracle(a,ops[j]);
          return ra===results[i]&&rb===results[j]&&key(b)===key(table);
        }
        if(!((!secondBeforeFirst&&matches(0,1))||(!firstBeforeSecond&&matches(1,0)))){
          bad++;if(!example)example={initial:t,ops,trace,results,table};
        }
        return;
      }
      for(const i of [0,1]){
        const j=1-i,p=pc[i];if(p===5)continue;
        if(p===1&&lock!==-1)continue;
        const next=pc.slice();next[i]++;
        const label=["invoke","lock","decide","commit","respond"][p];
        const log=trace.concat(`${i}:${label}`);
        if(p===0){walk(table,next,lock,results,firstBeforeSecond||(i===1&&pc[0]===5),secondBeforeFirst||(i===0&&pc[1]===5),log);}
        else if(p===1)walk(table,next,i,results,firstBeforeSecond,secondBeforeFirst,log);
        else if(p===2){
          if(lock!==i)throw Error("decision without lock");
          const res=results.slice();res[i]=decide(table,ops[i],m);
          walk(table,next,m==="earlyUnlock"?-1:lock,res,firstBeforeSecond,secondBeforeFirst,log);
        }else if(p===3){
          if(m!=="earlyUnlock"&&lock!==i)throw Error("commit without lock");
          walk(commit(table,ops[i],results[i],m),next,lock===i?-1:lock,results,firstBeforeSecond,secondBeforeFirst,log);
        }else walk(table,next,lock,results,firstBeforeSecond,secondBeforeFirst,log);
      }
    }
    walk(t,[0,0],-1,[null,null],false,false,[]);
    if(histories===0)throw Error("no completed history");
    return {histories,bad,overlap,example};
  }
  const mutants=["earlyUnlock","omitGlobalScan","stale","wrap","releaseSibling"];
  const kills=Object.fromEntries(mutants.map(m=>[m,0])), witnesses={};
  let scenarios=0,histories=0,overlapping=0;
  for(const t of initial)for(const a of operations)for(const b of operations){
    scenarios++;const ops=[a,b],r=check(t,ops,"");
    if(r.bad)throw Error("nonlinearizable baseline "+key(r.example));
    histories+=r.histories;overlapping+=r.overlap;
    for(const m of mutants){
      const x=check(t,ops,m);kills[m]+=x.bad;
      if(x.example&&!witnesses[m])witnesses[m]=x.example;
    }
  }
  if(!overlapping||Object.values(kills).some(n=>n===0))throw Error("coverage gap");
  return {initialStates:initial.length,operations:operations.length,scenarios,histories,overlapping,kills,witnesses};
}
const actual=verifyConcurrentLoanHistory();
const expected={"initialStates":34,"operations":12,"scenarios":4896,"histories":254592,"overlapping":244800,"kills":{"earlyUnlock":3504,"omitGlobalScan":19136,"stale":44096,"wrap":12064,"releaseSibling":9984}};
const {witnesses,...counts}=actual;
if(JSON.stringify(counts)!==JSON.stringify(expected))throw Error('unexpected history coverage');
console.log('ENUM_LOAN_HISTORY_PASS '+JSON.stringify(counts));
console.log('MUTATION_WITNESSES '+JSON.stringify(witnesses));
