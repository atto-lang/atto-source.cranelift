// Independent bounded virtual timer replay model, not Rust execution.
function timerModel(){
 const key=(a,b)=>a.deadline-b.deadline||a.id-b.id;
 const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
 function consume(s,target,expected,mutation=""){
  if(target<0||target<s.now)return null;
  const due=s.pending.filter(x=>x.deadline<=target);
  const next=due.reduce((best,x)=>!best||key(x,best)<0?x:best,null);
  if(!next)return null;
  const actual={...next,observed:target};
  if((mutation!=="ignore-id"&&actual.id!==expected.id)||(mutation!=="ignore-deadline"&&actual.deadline!==expected.deadline)||(mutation!=="ignore-time"&&actual.observed!==expected.observed))return mutation==="advance-on-denial"?{...s,now:target}:null;
  return {now:target,pending:s.pending.filter(x=>x.id!==actual.id)};
 }
 let cases=0,accepted=0,denied=0;
 const mutants={"ignore-id":0,"ignore-deadline":0,"ignore-time":0,"advance-on-denial":0};
 for(let a=0;a<3;a++)for(let b=0;b<3;b++)for(let c=0;c<3;c++)for(let mask=0;mask<8;mask++)for(let target=0;target<3;target++){
  let s={now:0,pending:[a,b,c].map((deadline,i)=>({id:i+1,deadline})).filter(x=>!(mask&(1<<(x.id-1))))};
  const oracle=s.pending.filter(x=>x.deadline<=target).sort(key);
  cases++;
  for(const event of oracle){
   const expected={...event,observed:target};
   const snapshot=JSON.stringify(s);
   const invalid=[{...expected,id:99},{...expected,deadline:expected.deadline+1},{...expected,observed:target+1}];
   for(const wrong of invalid){
    if(consume(s,target,wrong)!==null||JSON.stringify(s)!==snapshot)throw Error("denial");
    denied++;
    for(const m of Object.keys(mutants)){const n=consume(s,target,wrong,m);if(n!==null&&!same(n,s))mutants[m]++}
   }
   const n=consume(s,target,expected);
   if(!n||n.now!==target||n.pending.length!==s.pending.length-1||n.pending.some(x=>x.id===expected.id))throw Error("commit");
   s=n;accepted++;
  }
  if(consume(s,target,{id:0,deadline:0,observed:0})!==null)throw Error("empty");
  denied++;
 }
 if(Object.values(mutants).some(x=>!x))throw Error("undetected mutation");
 return {scope:"serialized three-timer host abstraction",cases,accepted,denied,mutants};
}
console.log(JSON.stringify(timerModel(),null,2));
