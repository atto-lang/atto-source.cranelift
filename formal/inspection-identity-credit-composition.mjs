// Bounded abstract composition: two grants, two generations each, two physical credits.
// Atomic transitions only. Not an implementation refinement, liveness or memory-model proof.
function verifyInspectionComposition(){
  const grants=2,epochs=2,capacity=2;
  const initial={next:[0,0],owner:[0,0],phase:[0,0,0,0],timed:[false,false,false,false],credit:0};
  const actions=[];
  for(let g=0;g<grants;g++){
    actions.push({g,op:"admit",e:0});
    for(let e=1;e<=epochs;e++) for(const op of ["start","queued-timeout","running-timeout","finish","drain","reject"]) actions.push({g,e,op});
  }
  const ix=(g,e)=>g*epochs+e-1;
  function step(s,a,mutant=""){
    const {g,e,op}=a;
    const n={next:[...s.next],owner:[...s.owner],phase:[...s.phase],timed:[...s.timed],credit:s.credit};
    const i=ix(g,e),p=s.phase[i],owns=s.owner[g]===e;
    if(op==="admit"){
      if(s.owner[g]!==0||s.next[g]===epochs||(s.credit>=capacity&&mutant!=="omit-capacity"))return null;
      const k=++n.next[g];n.owner[g]=k;n.phase[ix(g,k)]=1;n.credit++;
    }else if(op==="start"&&p===1&&owns)n.phase[i]=2;
    else if(op==="queued-timeout"&&p===1&&owns){n.phase[i]=3;n.owner[g]=0;n.timed[i]=true;if(mutant==="early-credit")n.credit--;}
    else if(op==="running-timeout"&&p===2&&owns&&!s.timed[i]){n.timed[i]=true;if(mutant==="running-release")n.owner[g]=0;}
    else if((op==="finish"&&p===2&&owns)||(op==="reject"&&p===1&&owns)){n.phase[i]=4;n.owner[g]=0;n.credit--;}
    else if(op==="drain"&&(p===3||(mutant==="duplicate-drain"&&p===4&&s.timed[i]))){n.phase[i]=4;n.credit--;if(mutant==="stale-release")n.owner[g]=0;}
    else return null;
    return n;
  }
  function invariant(s){
    let credit=0,active=0;
    for(let g=0;g<grants;g++){
      const owned=[];
      for(let e=1;e<=epochs;e++){
        const i=ix(g,e),p=s.phase[i];
        if((e<=s.next[g])!==(p!==0))return "generation frontier";
        if(p===1||p===2){owned.push(e);active++;}
        if(p===1||p===2||p===3)credit++;
        if(p===3&&!s.timed[i])return "revoked without timeout";
      }
      if(owned.length>1||s.owner[g]!== (owned[0]??0))return "grant identity";
    }
    if(s.credit!==credit||credit<active||credit>capacity||credit<0)return "physical credit";
    return null;
  }
  function explore(mutant){
    const queue=[[initial,[]]],seen=new Set([JSON.stringify(initial)]);
    let edges=0,denied=0;const covers={twoGrants:false,oldAndNew:false,runningTimeout:false,fullDebtDenial:false,retired:false};
    for(let k=0;k<queue.length;k++){
      const [s,trace]=queue[k],err=invariant(s);
      if(err)return {error:err,trace,states:seen.size,edges};
      covers.twoGrants ||= s.owner.every(x=>x!==0);
      covers.oldAndNew ||= s.phase[0]===3&&s.owner[0]===2;
      covers.runningTimeout ||= s.phase.some((p,i)=>p===2&&s.timed[i]);
      covers.retired ||= s.phase.every(p=>p===4);
      for(const a of actions){
        const n=step(s,a,mutant);
        if(!n){denied++;if(a.op==="admit"&&s.credit===capacity&&s.owner[a.g]===0&&s.next[a.g]<epochs&&s.phase.includes(3))covers.fullDebtDenial=true;continue;}
        edges++;
        const key=JSON.stringify(n);
        if(!seen.has(key)){seen.add(key);queue.push([n,[...trace,a]]);}
      }
    }
    return {states:seen.size,edges,denied,covers};
  }
  const baseline=explore("");
  if(baseline.error||Object.values(baseline.covers).some(x=>!x))throw Error(JSON.stringify(baseline));
  const mutants=Object.fromEntries(["early-credit","stale-release","running-release","omit-capacity","duplicate-drain"].map(m=>[m,explore(m)]));
  if(Object.values(mutants).some(r=>!r.error))throw Error("surviving mutant "+JSON.stringify(mutants));
  return {baseline,mutants};
}
console.log(JSON.stringify(verifyInspectionComposition()));
