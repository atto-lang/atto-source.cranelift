// Bounded abstract caller trap, cleanup and receipt composition. HOST_ONLY.
function verifyCallerTrapArbitration() {
  // Effective outcomes at the boundary, after any callback-specific escalation.
  // Host-fatal is an observed outcome only, not a promise that forced death drains.
  const ranks=["ok","throw","raise","panic","cancel","host-fatal"];
  const mutations=["last_tie","drop_secondary","early_publish","trap_terminal","skip_control","foreign_completion","inline_completion","replay_resume","reverse_cleanup","late_cancel"];
  const eq=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
  const occurrence=(rank,id)=>({rank,id});
  function run(body,inner,outer,cancelAt,parkMask,mut="") {
    const s={stage:0,phase:"open",pending:null,primary:occurrence(0,"normal"),secondary:[],control:[],order:[],publication:null};
    const fail=e=>{
      if(!e.rank)return;
      if(e.rank===3&&(mut!=="skip_control"||e.rank>s.primary.rank))s.control.push(e.id);
      if(e.rank>s.primary.rank||(mut==="last_tie"&&e.rank===s.primary.rank)){
        if(s.primary.rank&&mut!=="drop_secondary")s.secondary.push(s.primary.id);
        s.primary=e;
      }else if(mut!=="drop_secondary")s.secondary.push(e.id);
    };
    function settle(e) {
      s.order.push(s.stage);
      fail(e);s.stage++;s.pending=null;s.phase="open";
    }
    function complete(ticket,e) {
      if(s.phase!=="waiting"||(mut!=="foreign_completion"&&ticket!==`invocation-A:${s.stage}`))return false;
      s.pending=e;s.phase="ready";
      if(mut==="inline_completion")settle(e);
      return true;
    }
    function resume(ticket) {
      if(mut==="replay_resume"&&s.phase==="open"&&s.stage>0){s.order.push(s.stage-1);return true}
      if(s.phase!=="ready"||ticket!==`invocation-A:${s.stage}`)return false;
      settle(s.pending);return true;
    }
    function publish(){
      if(s.phase!=="open"||(s.stage!==3&&mut!=="early_publish"))return false;
      s.publication={tag:s.primary.rank===0?"Ok":s.primary.rank===1||mut==="trap_terminal"?"Err":"ESCAPE",id:s.primary.id,rank:s.primary.rank};
      s.phase="published";return true;
    }
    const cancel=()=>{if(s.phase!=="published"||mut==="late_cancel")fail(occurrence(4,"external-cancel"))};
    const check=(cond,msg)=>{if(!cond)throw Error(msg)};
    const denied=(f,msg)=>{const before=JSON.stringify(s);check(f()===false,msg);check(JSON.stringify(s)===before,msg+" mutated state")};
    const values=[body,inner,outer];
    for(let stage=0;stage<3;stage++){
      if(cancelAt===stage*2)cancel();
      denied(publish,"premature publication");
      const value=values[mut==="reverse_cleanup"&&stage>0?3-stage:stage];
      if(parkMask&(1<<stage)){
        s.phase="waiting";
        denied(()=>complete(`invocation-B:${stage}`,value),"foreign completion");
        denied(()=>resume(`invocation-A:${stage}`),"resume before receipt");
        if(cancelAt===stage*2+1)cancel();
        check(complete(`invocation-A:${stage}`,value),"valid receipt");
        check(s.phase==="ready"&&s.stage===stage,"completion must enqueue only");
        denied(()=>complete(`invocation-A:${stage}`,value),"duplicate completion");
        denied(publish,"publication before resume");
        check(resume(`invocation-A:${stage}`),"valid resume");
        denied(()=>resume(`invocation-A:${stage}`),"duplicate resume");
      }else{
        if(cancelAt===stage*2+1)cancel();
        settle(value);
      }
    }
    if(cancelAt===6)cancel();
    check(publish(),"publication after drain");
    const published=JSON.stringify(s);
    if(cancelAt===7)cancel();
    check(JSON.stringify(s)===published,"late cancellation changed outcome");
    denied(publish,"duplicate publication");
    return s;
  }
  function oracle(body,inner,outer,cancelAt) {
    // Independently derive the complete chronological occurrence inventory.
    const input=[body,inner,outer],events=[];
    for(let i=0;i<3;i++){
      if(cancelAt===2*i||cancelAt===2*i+1)events.push(occurrence(4,"external-cancel"));
      if(input[i].rank)events.push(input[i]);
    }
    if(cancelAt===6)events.push(occurrence(4,"external-cancel"));
    const max=Math.max(0,...events.map(e=>e.rank));
    const winner=events.find(e=>e.rank===max)||occurrence(0,"normal");
    return {primary:winner,secondary:events.filter(e=>e.id!==winner.id).map(e=>e.id).sort(),control:events.filter(e=>e.rank===3).map(e=>e.id),order:[0,1,2],publication:{tag:max===0?"Ok":max===1?"Err":"ESCAPE",id:winner.id,rank:max}};
  }
  let cases=0;const killed=new Set();
  for(let b=0;b<6;b++)for(let i=0;i<6;i++)for(let o=0;o<6;o++)for(let c=-1;c<=7;c++)for(let mask=0;mask<8;mask++){
    const args=[occurrence(b,"body"),occurrence(i,"inner"),occurrence(o,"outer"),c,mask];
    const want=oracle(...args);
    const good=s=>eq({primary:s.primary,secondary:s.secondary.slice().sort(),control:s.control,order:s.order,publication:s.publication},want);
    if(!good(run(...args)))throw Error("oracle mismatch "+JSON.stringify(args));
    cases++;
    for(const m of mutations)if(!killed.has(m)){try{if(!good(run(...args,m)))killed.add(m)}catch(e){killed.add(m)}}
  }
  if(killed.size!==mutations.length)throw Error("surviving mutants "+mutations.filter(m=>!killed.has(m)));
  return {cases,mutants_detected:killed.size,guest_executions:0,scope:"three effective outcomes, optional cancellation, completed serial cleanup; no forced-host-death, scheduler fairness, callback escalation or production refinement claim"};
}
console.log(JSON.stringify(verifyCallerTrapArbitration()));
