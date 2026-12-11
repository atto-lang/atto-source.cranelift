// Bounded reference only; not C++ refinement, unbounded proof or guest execution.
function verifyTemporalLexicalModel() {
  // Single reusable slot, two generations, three independently retained scope cells.
  // Atomic transitions abstract the actual state mutex and per-cell gate.
  const maxGen=2, cells=3;
  const initial={phase:0,gen:0,closed:false,scopes:Array.from({length:cells},()=>({mode:0,gen:0,live:false,busy:false}))};
  const actions=[["alloc"],["stop"]];
  for(let g=1;g<=maxGen;g++){
    actions.push(["destroy",g]);
    for(let i=0;i<cells;i++) for(const m of [1,2]) actions.push(["acquire",g,i,m]);
  }
  for(let i=0;i<cells;i++) for(const k of ["beginRead","beginWrite","end","close"])actions.push([k,i]);
  function step(s,a,mutant){
    const n={...s,scopes:s.scopes.map(v=>({...v}))};
    const [k,x,i,m]=a;
    const active=()=>n.scopes.filter(v=>v.live);
    const reclaim=()=>{if(n.phase===2&&(active().length===0||mutant==="earlyReclaim"))n.phase=n.gen===maxGen?3:0;};
    if(k==="alloc"&&!n.closed&&n.phase===0&&n.gen<maxGen){n.gen++;n.phase=1;}
    if(k==="stop"){n.closed=true;if(n.phase===1)n.phase=2;reclaim();}
    if(k==="destroy"&&n.phase===1&&n.gen===x){n.phase=2;reclaim();}
    if(k==="acquire"&&(!n.closed||mutant==="admitAfterStop")&&(n.phase===1||mutant==="admitAfterStop"&&n.phase===2)&&
       (n.gen===x||mutant==="staleAdmission")&&n.scopes[i].mode===0&&
       (mutant==="writerOverlap"||!active().some(v=>v.mode===2)&&!(m===2&&active().length))){
      n.scopes[i]={mode:m,gen:x,live:true,busy:false};
    }
    const v=n.scopes[x];
    if(v&&((k==="beginRead"||k==="beginWrite")&&(v.live||mutant==="revokedAccess"&&v.mode!==0)&&!v.busy&&(k==="beginRead"||v.mode===2)))v.busy=true;
    if(v&&k==="end"&&v.busy)v.busy=false;
    if(v&&k==="close"&&v.live&&(!v.busy||mutant==="closeWhileBusy")){v.live=false;reclaim();}
    return n;
  }
  function violation(s,a,n){
    const active=n.scopes.filter(v=>v.live);
    if(active.some(v=>v.gen!==n.gen||n.phase!==1&&n.phase!==2))return "physical lifetime or generation";
    if(active.some(v=>v.mode===2)&&active.length!==1)return "exclusive writer";
    if(n.scopes.some(v=>v.busy&&!v.live))return "operation outlives scope";
    if(s.closed&&!n.closed)return "STOP monotonicity";
    if(s.closed&&n.scopes.some((v,i)=>v.live&&!s.scopes[i].live))return "admission after STOP";
    if(s.scopes.some((v,i)=>v.mode!==0&&!v.live&&n.scopes[i].live))return "revoked cell resurrected";
    if(s.scopes.some((v,i)=>v.busy&&!n.scopes[i].busy&&!(a[0]==="end"&&a[1]===i)))return "in-flight operation interrupted";
    if(n.phase===2&&active.length===0)return "stranded reclamation";
    if(n.gen<s.gen||n.gen>maxGen||s.phase===3&&n.phase!==3)return "generation exhaustion";
    return "";
  }
  function explore(mutant=""){
    const key=s=>JSON.stringify(s), queue=[{s:initial,trace:[]}], seen=new Set([key(initial)]);
    let transitions=0,draining=0,quarantined=0,revoked=0;
    for(let j=0;j<queue.length;j++){
      const {s,trace}=queue[j];
      if(s.phase===2)draining++;
      if(s.phase===3)quarantined++;
      if(s.scopes.some(v=>v.mode!==0&&!v.live))revoked++;
      for(const a of actions){
        const n=step(s,a,mutant);transitions++;
        const why=violation(s,a,n);if(why)return {why,trace:[...trace,a]};
        const id=key(n);if(!seen.has(id)){seen.add(id);queue.push({s:n,trace:[...trace,a]});}
      }
    }
    return {states:seen.size,transitions,draining,quarantined,revoked};
  }
  const reference=explore();
  if(reference.why||!reference.draining||!reference.quarantined||!reference.revoked)throw Error(JSON.stringify(reference));
  const mutants={};
  for(const m of ["earlyReclaim","admitAfterStop","staleAdmission","writerOverlap","revokedAccess","closeWhileBusy"]){
    mutants[m]=explore(m);
    if(!mutants[m].why)throw Error("Undetected mutation "+m);
  }
  return {reference,mutants};
}
const result = verifyTemporalLexicalModel();
console.log(JSON.stringify(result));
