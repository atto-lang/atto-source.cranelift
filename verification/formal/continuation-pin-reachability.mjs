// Independent executable reference: serialized reachable states only.
// No production runtime refinement, scheduling fairness or allocation claim.
function verifyContinuationReachability() {
  const check=(b,m)=>{if(!b)throw Error(m)};
  const initial={s:0,f:false,p:false,w:false,r:false,a:0,d:0};
  const key=x=>JSON.stringify([x.s,x.f,x.p,x.w,x.r,x.a,x.d]);
  const same=(a,b)=>key(a)===key(b);
  const terminal=x=>x.s===13||x.s===14;
  const valid=x=>Number.isInteger(x.s)&&x.s>=0&&x.s<=14&&
    Number.isInteger(x.a)&&Number.isInteger(x.d)&&0<=x.d&&x.d<=x.a&&x.a<=1&&
    x.a-x.d===Number(x.p)&&x.f===(x.s>=1&&x.s<=11)&&
    (!(x.s>=2&&x.s<=7)||x.p)&&
    (!([0,1].includes(x.s)||x.s>=10)||!x.p)&&
    (![3,4,5].includes(x.s)||x.w)&&
    (!(x.s<=2||[6,7].includes(x.s)||x.s>=9)||!x.w)&&
    x.r===((x.s>=5&&x.s<=7)||[11,12].includes(x.s))&&
    (![0,1].includes(x.s)||x.a===0)&&
    (!((x.s>=2&&x.s<=7)||(x.s>=11&&x.s<=13))||x.a===1)&&
    (!x.w||x.p)&&(!x.p||x.f);
  function step(x,op,mutant=""){
    const y={...x};
    switch(op){
      case 0: if(x.s!==0)return x;Object.assign(y,{s:1,f:true});break;
      case 1: if(x.s!==1)return x;Object.assign(y,{s:2,p:true,a:x.a+1});break;
      case 2: if(x.s!==2||!x.p)return x;Object.assign(y,{s:3,w:true});break;
      case 3: if(x.s!==3||!x.p||!x.w)return x;y.s=4;break;
      case 4: if(x.s!==4||!x.p||!x.w)return x;Object.assign(y,{s:5,r:true});break;
      case 5: case 6:
        if((x.s!==5&&!(mutant==="duplicate_claim"&&x.s===6))||!x.r||!x.p)return x;
        Object.assign(y,{s:op===5?6:7,w:false});break;
      case 7: if(![6,7].includes(x.s)||!x.p)return x;
        Object.assign(y,{s:11,p:false,d:x.d+1});if(mutant==="early_receipt")y.r=false;break;
      case 8: if((x.s!==11||x.p)&&!(mutant==="pinned_scrub"&&x.s===6))return x;
        Object.assign(y,{s:12,f:false});break;
      case 9: if(x.s!==12||!x.r||x.f)return x;Object.assign(y,{s:13,r:false});break;
      case 10: if(x.s<1||x.s>4||x.r)return x;y.s=8;break;
      case 11: if(x.s!==8)return x;y.s=9;if(mutant!=="retained_wake")y.w=false;break;
      case 12: if(x.s!==9||x.w)return x;Object.assign(y,{s:10,p:false,d:x.d+Number(x.p||mutant==="unacquired_release")});break;
      case 13: if(x.s!==10||x.p||x.w||x.r)return x;Object.assign(y,{s:14,f:false});break;
      default:return x;
    }
    return y;
  }
  function transition(x,y,op){
    check(valid(y),"invalid next state "+key(y));
    if(same(x,y))return;
    check(y.s>x.s,"non-progress or repeated claim");
    check(!terminal(x),"terminal mutation");
    if(x.f&&!y.f)check(!x.p&&!x.w,"retirement with authority");
    if(x.r&&!y.r)check(!x.f&&op===9,"early receipt settlement");
    if(y.r&&!x.r)check(op===4&&y.f&&y.p,"publication without frame and pin");
    if(terminal(y))check(y.a===y.d&&!y.p&&!y.w&&!y.f&&!y.r,"unbalanced retirement");
  }
  const ops=Array.from({length:16},(_,i)=>i-1);
  const states=new Map([[key(initial),initial]]), queue=[initial];
  let singleTransitions=0,admitted=0;
  const seenOps=new Set();
  for(let i=0;i<queue.length;i++){
    const x=queue[i];check(valid(x),"invalid reachable state");
    let progress=0;
    for(const op of ops){
      const y=step(x,op);singleTransitions++;
      transition(x,y,op);
      if(!same(x,y)){admitted++;progress++;seenOps.add(op);}
      if(!states.has(key(y))){states.set(key(y),y);queue.push(y);}
    }
    check(terminal(x)?progress===0:progress>0,"unexpected dead end");
  }
  check(seenOps.size===14,"vacuous operation");
  const mutations=["early_receipt","unacquired_release","retained_wake","pinned_scrub","duplicate_claim"];
  for(const mutant of mutations){
    let detected=false;
    for(const x of queue)for(const op of ops){
      try{transition(x,step(x,op,mutant),op);}
      catch{detected=true;}
      if(mutant==="duplicate_claim"&&x.s===6&&[5,6].includes(op)&&step(x,op,mutant)!==x)detected=true;
    }
    check(detected,"undetected mutant "+mutant);
  }
  // Serialized two-continuation interleavings; capacity is an abstract pin
  // bound, not a real allocator, atomic claim implementation or liveness proof.
  const pairReports=[];
  for(const cap of [1,2]){
    const pk=v=>v.map(key).join("|");
    const q=[[initial,initial]],seen=new Set([pk(q[0])]);
    let transitions=0,denied=0,terminals=0;
    for(let i=0;i<q.length;i++){
      const x=q[i];check(x.every(valid),"invalid pair");
      check(x.reduce((n,v)=>n+Number(v.p),0)<=cap,"pin capacity");
      let progress=0;
      if(x.every(terminal))terminals++;
      for(const index of [0,1])for(const op of ops){
        let y=step(x[index],op);
        if(!x[index].p&&y.p&&x.filter(v=>v.p).length===cap){y=x[index];denied++;}
        transition(x[index],y,op);
        const next=x.slice();next[index]=y;
        check(next[1-index]===x[1-index],"peer mutated");
        check(next.reduce((n,v)=>n+Number(v.p),0)<=cap,"pair overcommit");
        transitions++;
        if(!same(x[index],y))progress++;
        const k=pk(next);if(!seen.has(k)){seen.add(k);q.push(next);}
      }
      check(x.every(terminal)?progress===0:progress>0,"pair dead end");
    }
    pairReports.push({capacity:cap,states:q.length,transitions,capacityDenials:denied,terminalPairs:terminals});
  }
  return {singleStates:queue.length,singleTransitions,admitted,operations:seenOps.size,mutations:mutations.length,pairs:pairReports};
}
console.log(JSON.stringify(verifyContinuationReachability()));
