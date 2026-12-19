// Conditional progress reference: each visit completes, target remains pending,
// capacity available at target visit, cursor not reset. No real-time bound.
function verify(){
 let cases=0,checks=0,visits=0,mutants={reset:0,skip:0};
 const check=x=>{checks++;if(!x)throw Error("invariant")};
 // Capacity available at every visit; other actors may become pending again.
 // Target is continuously pending. Adversarial pending mask per visit is
 // irrelevant to distance as long as cursor progresses by one.
 for(let n=1;n<=8;n++)for(let start=0;start<n;start++)for(let target=0;target<n;target++)for(let budget=1;budget<=n;budget++)for(let mask=0;mask<(1<<n);mask++){
  if(!(mask&(1<<target)))continue;
  let cursor=start,seen=false,steps=0,calls=0;
  while(!seen&&steps<n){calls++;
    for(let i=0;i<budget;i++){
      const id=cursor;cursor=(cursor+1)%n;steps++;visits++;
      if(id===target){seen=true;break}
      if(mask&(1<<id))break;
    }
  }
  cases++;
  check(seen);check(steps===((target-start+n)%n)+1);check(calls<=n);check(steps<=n);
  // Mutation controls: resetting to slot zero or skipping alternate slots.
  let m=0,hit=false;
  for(let call=0;call<n;call++){m=0;for(let j=0;j<budget;j++){if(m===target){hit=true;break}if(mask&(1<<m))break;m=(m+1)%n;}if(hit)break;}
  if(!hit)mutants.reset++;
  m=start;hit=false;
  for(let j=0;j<n;j++){if(m===target){hit=true;break}m=(m+2)%n;}
  if(!hit)mutants.skip++;
 }
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"CONDITIONAL_ROUND_ROBIN_BOUND",cases,checks,visits,mutants};
}
console.log(JSON.stringify(verify()));
