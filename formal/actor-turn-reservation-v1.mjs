// Bounded cross-domain actor turn reservation/retirement reference.
function verifyTurnReservation(){
 // Two independent actor domains; one reusable slot per domain, two incarnations,
 // two issuances per incarnation, one in-flight acquiring caller per actor.
 // SC atomic actions, not the C++ memory model or physical scheduler refinement.
 const initial=[0,1].map(()=>({epoch:1,sealed:false,stage:"idle",seq:0,slot:"empty",retired:false}));
 const actions=[];
 for(let i=0;i<2;i++){
   for(const op of ["begin","claim","publish","rollback","finish","seal","retire","recycle"])actions.push({i,op});
   for(let actor=0;actor<2;actor++)for(let epoch=1;epoch<=2;epoch++)for(let seq=1;seq<=2;seq++)actions.push({i,op:"release",actor,epoch,seq});
 }
 const mutants=["begin-sealed","ignore-inflight","publish-sealed","rollback-published","finish-reserved","foreign-actor","stale-epoch","stale-seq","early-recycle","cross-domain-retire","double-release"];
 const key=s=>JSON.stringify(s), equal=(a,b)=>key(a)===key(b);
 function step(s,a,m=""){
   const x=s[a.i],t=[...s],y=t[a.i]={...x},peer=1-a.i;
   switch(a.op){
   case "begin": if((!x.sealed||m==="begin-sealed")&&!x.retired&&x.stage==="idle")y.stage="reserved";break;
   case "claim": if(x.stage==="reserved"&&x.slot==="empty"&&x.seq<2){y.seq++;y.slot="provisional";y.stage="claimed";}break;
   case "publish": if(x.stage==="claimed"&&(!x.sealed||m==="publish-sealed")){y.slot="published";y.stage="settling";}break;
   case "rollback": if((x.stage==="claimed"&&x.sealed)||(m==="rollback-published"&&x.slot==="published")){y.slot="empty";y.stage="settling";}break;
   case "finish": if(x.stage==="settling"||x.stage==="reserved"&&(x.slot!=="empty"||x.seq===2||x.sealed||m==="finish-reserved"))y.stage="idle";break;
   case "seal": y.sealed=true;break;
   case "retire": if(x.sealed&&!x.retired&&x.slot==="empty"&&(x.stage==="idle"||m==="ignore-inflight")){y.retired=true;if(m==="cross-domain-retire")t[peer]={...s[peer],retired:true};}break;
   case "recycle": if((x.retired||m==="early-recycle"&&x.sealed)&&x.epoch<2)Object.assign(y,initial[a.i],{epoch:x.epoch+1});break;
   case "release": if((x.slot==="published"||m==="double-release"&&x.slot==="empty"&&x.seq>0)&&(a.actor===a.i||m==="foreign-actor")&&(a.epoch===x.epoch||m==="stale-epoch")&&(a.seq===x.seq||m==="stale-seq")){y.slot="empty";if(x.slot==="empty")y.seq=0;}break;
   default:throw Error(a.op);
   }return t;
 }
 function violation(s,t,a){
   const x=s[a.i],y=t[a.i];
   if(!equal(s[1-a.i],t[1-a.i]))return "foreign actor changed";
   if(y.retired&&(!y.sealed||y.stage!=="idle"||y.slot!=="empty"))return "retirement before physical quiescence";
   if((y.slot==="provisional")!==(y.stage==="claimed"))return "unpublished slot/caller debt mismatch";
   if(y.epoch!==x.epoch&&!x.retired)return "reuse before retirement";
   if(y.epoch===x.epoch&&y.seq<x.seq)return "nonmonotonic ticket";
   if(a.op==="begin"&&x.sealed&&!equal(x,y))return "admission after seal";
   if(a.op==="publish"&&x.sealed&&!equal(x,y))return "publication after seal";
   if(a.op==="rollback"&&x.slot==="published"&&!equal(x,y))return "rollback consumed published credit";
   if(a.op==="finish"&&x.stage==="reserved"&&x.slot==="empty"&&x.seq<2&&!x.sealed&&!equal(x,y))return "reservation abandoned without claim attempt";
   if(a.op==="release"){
      const accept=x.slot==="published"&&a.actor===a.i&&a.epoch===x.epoch&&a.seq===x.seq;
      if(accept?y.slot!=="empty":!equal(x,y))return "release must match exact published capability";
   }
   return null;
 }
 const queue=[initial],seen=new Map([[key(initial),{parent:null,action:null}]]),killed={},coverage={twoActorsLive:false,sameSlotReissued:false,recycledLive:false,sealedInFlight:false,sealedClaimed:false,releasedBeforeFinish:false,peerProgressAfterRetire:false};
 const witness=(s,a)=>{const w=[a];let p=seen.get(key(s));while(p.parent!==null){w.push(p.action);p=seen.get(p.parent)}return w.reverse()};
 let edges=0;
 for(let k=0;k<queue.length;k++){
   const s=queue[k];
   coverage.twoActorsLive ||= s.every(x=>x.slot==="published");
   coverage.sameSlotReissued ||= s.some(x=>x.seq===2&&x.slot==="published");
   coverage.recycledLive ||= s.some(x=>x.epoch===2&&x.slot==="published");
   coverage.sealedInFlight ||= s.some(x=>x.sealed&&x.stage==="reserved");
   coverage.sealedClaimed ||= s.some(x=>x.sealed&&x.stage==="claimed");
   coverage.releasedBeforeFinish ||= s.some(x=>x.stage==="settling"&&x.slot==="empty");
   coverage.peerProgressAfterRetire ||= s.some((x,i)=>x.retired&&s[1-i].slot==="published");
   for(const a of actions){
     const t=step(s,a);edges++;const bad=violation(s,t,a);if(bad)throw Error(JSON.stringify({bad,trace:witness(s,a)}));
     const id=key(t);if(!seen.has(id)){seen.set(id,{parent:key(s),action:a});queue.push(t);}
     for(const m of mutants)if(!killed[m]){
       const issue=violation(s,step(s,a,m),a);if(issue)killed[m]={issue,trace:witness(s,a)};
     }
   }
 }
 if(!Object.values(coverage).every(Boolean)||mutants.some(m=>!killed[m]))throw Error(JSON.stringify({coverage,killed:Object.keys(killed)}));
 return {classification:"BOUNDED_SC_TURN_RESERVATION_ONLY",states:seen.size,edges,coverage,mutationsKilled:Object.keys(killed).length,killed};
}
console.log(JSON.stringify(verifyTurnReservation(), null, 2));
