// Abstract split-step model of the inspection retirement protocol, motivated by Java #3029.
// Sequentially consistent abstract transitions; no JMM, timer liveness or implementation refinement.
function checkInspectionRetirementOrdering(){
  // One old request and one successor. Split phase claim, grant release,
  // physical credit release, publication, and rejection recording.
  const initial={phase:0,owner:1,grantReleased:false,slotReleased:false,oldCredit:1,newCredit:0,captureDone:false,everStarted:false,timer:"none",rejected:false,result:"none"};
  const key=JSON.stringify;
  function successors(s,mutant){
    const out=[];
    const add=(op,patch)=>out.push([op,{...s,...patch}]);
    const canRetire=s.phase===3||s.captureDone;
    if(s.phase===0)add("start",{phase:1,everStarted:true});
    if(s.phase===1&&!s.captureDone)add("capture-finished",{captureDone:true});
    if(s.timer==="none"&&s.phase===0)add("queued-timeout-claims",{phase:2,timer:"queued"});
    if(s.timer==="none"&&s.phase===1)add("running-timeout-observes",{timer:"running"});
    if(!s.rejected)add("record-transport-rejection",{rejected:true});
    if(s.rejected&&(s.phase===0||s.phase===2))add("reject-claims-phase",{phase:3});
    if(s.phase===2)add("revoked-control-drains",{phase:3});
    if(!s.grantReleased&&(s.phase===2||canRetire||(mutant==="release-running"&&s.phase===1)))add("retire-old-grant",{grantReleased:true,owner:0});
    if(s.grantReleased&&!s.slotReleased&&(canRetire||(mutant==="early-credit"&&s.phase===2)))add("retire-old-slot",{slotReleased:true,oldCredit:0});
    if(s.phase===1&&s.captureDone&&s.slotReleased)add("finish-phase",{phase:3});
    if(s.owner===0&&s.newCredit===0)add("admit-successor",{owner:2,newCredit:1});
    if(mutant==="stale-release"&&s.grantReleased&&s.owner===2)add("repeat-old-grant-release",{owner:0});
    if(s.result==="none"){
      if(s.timer==="queued"&&(s.grantReleased||mutant==="queued-publish-first"))add("publish-queued-timeout",{result:"queued-timeout"});
      if(s.timer==="running")add("publish-running-timeout",{result:"running-timeout"});
      if(s.rejected&&((s.phase===3&&s.slotReleased)||(mutant==="reject-running"&&s.phase===1)||(mutant==="reject-before-credit"&&s.phase===3)))add("publish-transport-failure",{result:"rejected"});
      if(s.phase===3&&s.captureDone&&!s.rejected&&s.slotReleased)add("publish-success",{result:"success"});
    }
    return out;
  }
  function invariant(s){
    if(s.owner===2&&s.newCredit!==1||s.newCredit===1&&s.owner!==2)return "stale successor ownership";
    if(!s.grantReleased&&s.owner!==1||s.grantReleased&&s.owner===1)return "old grant identity";
    if(s.slotReleased!==(s.oldCredit===0)||s.oldCredit+s.newCredit>2)return "credit accounting";
    if(s.slotReleased&&!s.grantReleased)return "credit returned before grant retirement";
    if(s.slotReleased&&s.phase!==3&&!s.captureDone)return "credit returned before physical retirement";
    if(s.everStarted&&!s.captureDone&&s.grantReleased)return "live capture lost grant";
    if(s.result==="queued-timeout"&&!s.grantReleased)return "queued timeout published before grant release";
    if((s.result==="rejected"||s.result==="success")&&!s.slotReleased)return "non-timeout result published before physical retirement";
    if(s.timer==="queued"&&s.everStarted)return "revoked capture started";
    return null;
  }
  function explore(mutant){
    const work=[[initial,[]]],seen=new Set([key(initial)]);
    let edges=0;const covers={queuedReuseBeforeDrain:false,runningTimeout:false,rejectDuringCapture:false,rejectAfterPhaseBeforeCredit:false,success:false};
    for(let i=0;i<work.length;i++){
      const [s,trace]=work[i],error=invariant(s);
      if(error)return {error,trace,states:seen.size,edges};
      covers.queuedReuseBeforeDrain ||= s.timer==="queued"&&s.owner===2&&!s.slotReleased;
      covers.runningTimeout ||= s.result==="running-timeout"&&!s.captureDone;
      covers.rejectDuringCapture ||= s.phase===1&&s.rejected&&!s.captureDone&&s.result==="none";
      covers.rejectAfterPhaseBeforeCredit ||= s.phase===3&&s.rejected&&!s.slotReleased&&s.result==="none";
      covers.success ||= s.result==="success";
      for(const [op,n] of successors(s,mutant)){
        edges++;
        const k=key(n);if(!seen.has(k)){seen.add(k);work.push([n,[...trace,op]]);}
      }
    }
    return {states:seen.size,edges,covers};
  }
  const baseline=explore("");
  if(baseline.error||Object.values(baseline.covers).some(x=>!x))throw Error(JSON.stringify(baseline));
  const mutants=Object.fromEntries(["release-running","early-credit","stale-release","queued-publish-first","reject-running","reject-before-credit"].map(m=>[m,explore(m)]));
  if(Object.values(mutants).some(x=>!x.error))throw Error("surviving mutant "+JSON.stringify(mutants));
  return {baseline,mutants};
}
console.log(JSON.stringify(checkInspectionRetirementOrdering()));
