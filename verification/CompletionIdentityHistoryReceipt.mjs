// Candidate normalized three-operation history receipt; abstract oracle, not runtime provenance.
// V1 is managed boolean results; V2 retains native typed advance outcomes.
function checkReceipt(r) {
  const exact=(x,keys)=>x!==null&&typeof x==="object"&&!Array.isArray(x)&&Object.keys(x).sort().join(",")===keys.split(",").sort().join(",");
  const fail=()=>{throw Error("invalid completion history receipt");};
  const bit=x=>typeof x==="boolean";
  const ops=["claim0","claim1","cancel0","cancel1","close","advance","release","ready"];
  const typed=r?.schema==="atto.completion.history.v2";
  if(!exact(r,"schema,preclaim,events,final")||(!typed&&r.schema!=="atto.completion.history.v1")||!bit(r.preclaim)||!Array.isArray(r.events)||r.events.length!==3)fail();
  const endpoints=new Set();
  for(const e of r.events) {
    if(!exact(e,typed?"op,begin,end,result,status":"op,begin,end,result")||!ops.includes(e.op)||!bit(e.result)||!Number.isInteger(e.begin)||!Number.isInteger(e.end)||e.begin<0||e.end>5||e.begin>=e.end||endpoints.has(e.begin)||endpoints.has(e.end))fail();
    if(typed) {
      const statuses=e.op==="advance"?["advanced","closed","stale_generation","execution_retained"]:["yes","no"];
      if(!statuses.includes(e.status)||e.result!==(e.status==="yes"||e.status==="advanced"))fail();
    }
    endpoints.add(e.begin); endpoints.add(e.end);
  }
  const f=r.final;
  if(!exact(f,"pending,running,generation,closed,original_active")||!Array.isArray(f.pending)||f.pending.length!==2||!f.pending.every(bit)||!Number.isInteger(f.running)||f.running<0||f.running>2||![1,2].includes(f.generation)||!bit(f.closed)||!bit(f.original_active)||f.running+f.pending.filter(Boolean).length>2||(f.original_active&&(!r.preclaim||f.running===0))||(f.closed&&f.pending.some(Boolean)))fail();
  const permutations=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
  for(const order of permutations) {
    if(order.some((i,k)=>order.slice(k+1).some(j=>r.events[j].end<r.events[i].begin)))continue;
    const pending=new Set(r.preclaim?[1]:[0,1]),leases=new Set(r.preclaim?["original"]:[]);
    let generation=1,closed=false,valid=true;
    for(const i of order) {
      const op=r.events[i].op;
      let result=false,status;
      if(op==="claim0"||op==="claim1") {
        result=pending.delete(Number(op[5])); if(result)leases.add(i);
      } else if(op==="cancel0"||op==="cancel1") result=pending.delete(Number(op[6]));
      else if(op==="close") {result=!closed;if(result){closed=true;pending.clear();}}
      else if(op==="advance") {status=closed?"closed":generation!==1?"stale_generation":leases.size?"execution_retained":"advanced";result=status==="advanced";if(result){generation=2;pending.clear();}}
      else if(op==="release") result=leases.delete("original");
      else if(op==="ready") result=closed&&leases.size===0&&pending.size===0;
      if(result!==r.events[i].result||(typed&&(status??(result?"yes":"no"))!==r.events[i].status)){valid=false;break;}
    }
    if(valid&&f.pending[0]===pending.has(0)&&f.pending[1]===pending.has(1)&&f.running===leases.size&&f.generation===generation&&f.closed===closed&&f.original_active===leases.has("original"))return true;
  }
  return false;
}
function selfTest() {
  const cases=[[false,["claim0","cancel0","close"]],[false,["claim0","claim0","advance"]],[false,["claim0","claim1","close"]],[false,["claim0","advance","close"]],[false,["advance","advance","cancel1"]],[false,["cancel0","cancel1","advance"]],[true,["release","close","ready"]],[true,["release","advance","claim1"]],[true,["release","advance","close"]],[true,["close","ready","claim1"]],[false,["close","close","ready"]],[true,["release","cancel1","claim1"]],[true,["claim1","release","release"]],[false,["claim0","release","close"]],[true,["release","release","advance"]]];
  const permutations=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
  const require=x=>{if(!x)throw Error("history self-test mismatch");};
  let histories=0,wrongReturn=0,wrongFinal=0,wrongOrder=0,oldRelease=0,overlap=0;
  // Scalar oracle deliberately separate from checker lease-set transition.
  function build(preclaim,ops,order,aggregate=false) {
    let p=[!preclaim,true],running=Number(preclaim),g=1,c=false,original=preclaim;
    const events=new Array(3);
    for(let k=0;k<3;k++) {
      const i=order[k],op=ops[i];let ok=false;
      switch(op) {
        case "claim0":case "claim1":{const n=op==="claim0"?0:1;if(p[n]){p[n]=false;running++;ok=true;}break;}
        case "cancel0":case "cancel1":{const n=op==="cancel0"?0:1;if(p[n]){p[n]=false;ok=true;}break;}
        case "close":if(!c){c=true;p=[false,false];ok=true;}break;
        case "advance":if(!c&&g===1&&running===0){g=2;p=[false,false];ok=true;}break;
        case "release":if(aggregate?running>0:original){running--;original=false;ok=true;}break;
        case "ready":ok=c&&running===0&&!p[0]&&!p[1];break;
      }
      events[i]={op,begin:2*k,end:2*k+1,result:ok};
    }
    return {schema:"atto.completion.history.v1",preclaim,events,final:{pending:p,running,generation:g,closed:c,original_active:original}};
  }
  for(const [pre,ops] of cases)for(const order of permutations) {
    const r=build(pre,ops,order);require(checkReceipt(r));histories++;
    const bad=JSON.parse(JSON.stringify(r));bad.events[order[0]].result=!bad.events[order[0]].result;require(!checkReceipt(bad));wrongReturn++;
    const other=build(pre,ops,order);other.final.generation=3-other.final.generation;require(!checkReceipt(other));wrongFinal++;
    const reversed=build(pre,ops,order.slice().reverse());
    const mismatch=r.events.some((e,i)=>e.result!==reversed.events[i].result)||JSON.stringify(r.final)!==JSON.stringify(reversed.final);
    if(mismatch){reversed.events.forEach((e,i)=>{e.begin=r.events[i].begin;e.end=r.events[i].end;});require(!checkReceipt(reversed));wrongOrder++;}
    const mutant=build(pre,ops,order,true);if(JSON.stringify(mutant)!==JSON.stringify(r)){require(!checkReceipt(mutant));oldRelease++;}
    const simultaneous=JSON.parse(JSON.stringify(r));simultaneous.events.forEach((e,i)=>{e.begin=i;e.end=i+3;});require(checkReceipt(simultaneous));overlap++;
  }
  const seed=build(false,["claim0","cancel0","close"],[0,1,2]);
  const malformed=[
    r=>r.events[1].begin=r.events[0].begin,
    r=>r.events[0].result=1,
    r=>r.events[0].op="unknown",
    r=>r.events.pop(),
    r=>r.final.running=3,
    r=>r.extra=true,
    r=>r.schema="unknown",
    r=>r.events[0].end=r.events[0].begin
  ];
  for(const corrupt of malformed){const r=JSON.parse(JSON.stringify(seed));corrupt(r);let rejected=false;try{checkReceipt(r);}catch{rejected=true;}require(rejected);}
  require(histories===90&&overlap===90&&oldRelease===6&&wrongOrder>0);
  return {histories,overlap,operations:histories*3,wrongReturn,wrongFinal,wrongOrder,oldRelease,malformed:malformed.length};
}

// Input is a bounded canonical JSON-lines stream, not arbitrary JSON.
// Round-trip equality rejects duplicate keys, alternate encodings and whitespace.
function checkBatch(raw, profile) {
  const fail=()=>{throw Error("invalid completion history batch");};
  if(typeof raw!=="string"||raw.length>4_194_304||!raw.endsWith("\n")||!["native","managed"].includes(profile))fail();
  const lines=raw.slice(0,-1).split("\n");
  const scenarios=[[false,["claim0","cancel0","close"]],[false,["claim0","claim0","advance"]],[false,["claim0","claim1","close"]],[false,["claim0","advance","close"]],[false,["advance","advance","cancel1"]],[false,["cancel0","cancel1","advance"]],[true,["release","close","ready"]],[true,["release","advance","claim1"]],[true,["release","advance","close"]],[true,["close","ready","claim1"]],[false,["close","close","ready"]],[true,["release","cancel1","claim1"]],[true,["claim1","release","release"]],[false,["claim0","release","close"]],[true,["release","release","advance"]]];
  const key=(pre,ops)=>JSON.stringify([pre,ops]);
  const expected=new Map(scenarios.map(([pre,ops],i)=>[key(pre,ops),{count:(profile==="managed"||i<12?256:0)+6,orders:new Set(),serialCount:0,fullOverlap:0,forced:profile==="managed"&&i>=12}]));
  const counts=new Map();
  const target=profile==="native"?3162:3930;
  if(lines.length!==target)fail();
  let overlap=0,ordered=0;
  for(const line of lines) {
    if(line.length>1024)fail();
    const r=JSON.parse(line);
    if(JSON.stringify(r)!==line||r.schema!==(profile==="native"?"atto.completion.history.v2":"atto.completion.history.v1")||!checkReceipt(r))fail();
    const k=key(r.preclaim,r.events.map(e=>e.op)),want=expected.get(k);
    if(!want)fail();
    counts.set(k,(counts.get(k)||0)+1);
    const order=[0,1,2].sort((a,b)=>r.events[a].begin-r.events[b].begin);
    const serial=order.every((i,j)=>j===0||r.events[order[j-1]].end<r.events[i].begin);
    const fullyOverlapping=Math.max(...r.events.map(e=>e.begin))<Math.min(...r.events.map(e=>e.end));
    if(serial){ordered++;want.serialCount++;want.orders.add(order.join(""));}else overlap++;
    if(fullyOverlapping)want.fullOverlap++;
  }
  if(!overlap||ordered<90||[...expected].some(([k,v])=>counts.get(k)!==v.count||v.orders.size!==6||(v.forced&&(v.serialCount!==6||v.fullOverlap!==256))))fail();
  return {profile,histories:lines.length,operations:lines.length*3,scenarios:expected.size,ordered,overlap};
}
function batchSelfTest() {
  const scenarios=[[false,["claim0","cancel0","close"]],[false,["claim0","claim0","advance"]],[false,["claim0","claim1","close"]],[false,["claim0","advance","close"]],[false,["advance","advance","cancel1"]],[false,["cancel0","cancel1","advance"]],[true,["release","close","ready"]],[true,["release","advance","claim1"]],[true,["release","advance","close"]],[true,["close","ready","claim1"]],[false,["close","close","ready"]],[true,["release","cancel1","claim1"]],[true,["claim1","release","release"]],[false,["claim0","release","close"]],[true,["release","release","advance"]]];
  const permutations=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
  function fixture(preclaim,ops,order,concurrent,typed) {
    let pending=[!preclaim,true],running=Number(preclaim),generation=1,closed=false,original_active=preclaim;
    const events=[];
    for(let k=0;k<3;k++){
      const i=order[k],op=ops[i];let result=false,status;
      switch(op){
        case "claim0":case "claim1":{const j=Number(op[5]);if(pending[j]){pending[j]=false;running++;result=true;}break;}
        case "cancel0":case "cancel1":{const j=Number(op[6]);result=pending[j];pending[j]=false;break;}
        case "close":if(!closed){closed=true;pending=[false,false];result=true;}break;
        case "advance":status=closed?"closed":generation!==1?"stale_generation":running?"execution_retained":"advanced";if(status==="advanced"){generation=2;pending=[false,false];result=true;}break;
        case "release":if(original_active){original_active=false;running--;result=true;}break;
        case "ready":result=closed&&!running&&!pending.some(Boolean);break;
      }
      events[i]={op,begin:concurrent?i:2*k,end:concurrent?i+3:2*k+1,result};
      if(typed)events[i].status=status??(result?"yes":"no");
    }
    return JSON.stringify({schema:typed?"atto.completion.history.v2":"atto.completion.history.v1",preclaim,events,final:{pending,running,generation,closed,original_active}});
  }
  function make(profile){
    const lines=[];
    scenarios.forEach(([pre,ops],i)=>{
      for(const order of permutations)lines.push(fixture(pre,ops,order,false,profile==="native"));
      if(profile==="managed"||i<12)for(let j=0;j<256;j++)lines.push(fixture(pre,ops,permutations[j%6],true,profile==="native"));
    });
    return lines;
  }
  const join=lines=>lines.join("\n")+"\n";
  const n=make("native"),m=make("managed");
  const native=checkBatch(join(n),"native"),managed=checkBatch(join(m),"managed");
  const corruptions=[
    a=>a.pop(),
    a=>a[0]=a[1],
    a=>a[0]=a[0].replace('"preclaim":false','"preclaim":false,"preclaim":false'),
    a=>a[0]=" "+a[0],
    a=>{const r=JSON.parse(a[0]);r.events[0].result=!r.events[0].result;a[0]=JSON.stringify(r);},
    a=>{const r=JSON.parse(a[0]);r.final.generation=3-r.final.generation;a[0]=JSON.stringify(r);},
    a=>a[0]=a[262],
    a=>a[0]="x".repeat(1025),
    a=>{const r=JSON.parse(a[0]);r.schema="atto.completion.history.v1";for(const e of r.events)delete e.status;a[0]=JSON.stringify(r);},
    a=>{const r=JSON.parse(a[0]);delete r.events[0].status;a[0]=JSON.stringify(r);}
  ];
  let rejected=0;
  for(const mutate of corruptions){const a=n.slice();mutate(a);let blocked=false;try{checkBatch(join(a),"native");}catch{blocked=true;}if(!blocked)throw Error("batch mutant survived");rejected++;}
  // Every identity scenario requires 256 fully overlapping managed histories,
  // not merely a global overlap count and six distinct serial orders.
  let forcedOverlapMutants=0;
  for(let i=12;i<15;i++){
    const [pre,ops]=scenarios[i];
    const at=i*262+6;
    for(const partial of [false,true]){
      const a=m.slice();
      const r=JSON.parse(fixture(pre,ops,[0,1,2],false,false));
      if(partial){r.events[1].begin=2;r.events[1].end=4;r.events[2].begin=3;r.events[2].end=5;}
      if(!checkReceipt(r))throw Error("invalid coverage mutant fixture");
      a[at]=JSON.stringify(r);
      let blocked=false;try{checkBatch(join(a),"managed");}catch{blocked=true;}
      if(!blocked)throw Error("forced-overlap coverage mutant survived");
      forcedOverlapMutants++;
    }
  }
  if(forcedOverlapMutants!==6)throw Error("incomplete overlap mutation coverage");
  let typedDenialMutants=0;
  const observed=new Set();
  for(const [pre,ops] of scenarios)for(const order of permutations){
    const r=JSON.parse(fixture(pre,ops,order,false,true));
    for(const e of r.events)if(e.op==="advance"){
      observed.add(e.status);
      if(e.result)continue;
      const original=e.status;
      for(const alternative of ["closed","stale_generation","execution_retained"]){
        if(alternative===original)continue;
        e.status=alternative;
        if(checkReceipt(r))throw Error("typed denial mutant survived");
        typedDenialMutants++;
      }
      e.status=original;
    }
  }
  if(observed.size!==4||!typedDenialMutants)throw Error("incomplete typed coverage");
  return {native,managed,rejected,forcedOverlapMutants,typedDenialMutants,advanceStatuses:observed.size};
}
export {checkReceipt,checkBatch};
if(process.argv.includes('--self-test')) console.log(JSON.stringify(selfTest()));
else if(process.argv.includes('--batch-self-test')) console.log(JSON.stringify(batchSelfTest()));
else if(process.argv[2]==='--batch' && process.argv.length===5) {
  const {openSync,readSync,closeSync,fstatSync}=await import('node:fs');
  const fd=openSync(process.argv[4],'r');
  try {
    const st=fstatSync(fd);
    if(!st.isFile()||st.size>4_194_304) throw Error('invalid receipt file');
    const buf=Buffer.alloc(4_194_305);
    let count=0;
    while(count<buf.length){const n=readSync(fd,buf,count,buf.length-count,null);if(!n)break;count+=n;}
    if(count>4_194_304)throw Error('receipt file exceeds limit');
    const raw=new TextDecoder('utf-8',{fatal:true}).decode(buf.subarray(0,count));
    console.log(JSON.stringify(checkBatch(raw,process.argv[3])));
  } finally {closeSync(fd);}
}
