// Actor lifetime composition: bounded executable reference, not compiler/runtime evidence.
function verifyActorLifecycleComposition() {
  // One actor slot, two incarnations, two code revisions, capacity-one mailbox.
  // Each incarnation/revision can issue one ticket per lane (CPU read/read, GPU write).
  // Sequentially consistent atomic transitions, not a runtime or liveness proof.
  const initial={epoch:1,rev:1,phase:"open",mail:"empty",lanes:[0,0,0],unknown:false,cancel:false};
  // Lane values: 0 unused, 1 physically live, 2 completed. Tickets include epoch/rev/lane.
  const live=s=>s.lanes.includes(1);
  const debt=s=>s.mail==="queued"||s.mail==="running"||live(s);
  const key=s=>JSON.stringify(s);
  const ops=["send","dispatch","finish","freeze","publish","abort","stop","retire","restart","cancel","unknown"];
  const actions=ops.map(op=>({op}));
  for(let lane=0;lane<3;lane++){
    actions.push({op:"acquire",lane});
    for(let epoch=1;epoch<=2;epoch++)for(let rev=1;rev<=2;rev++)
      for(let origin=0;origin<3;origin++)actions.push({op:"complete",lane,epoch,rev,origin});
  }
  const mutants=["publish-live","retire-live","stale-epoch","stale-revision","foreign-lane","cancel-releases","unknown-releases","admit-after-freeze","overlap-writer","restart-early","drop-queued","abort-after-stop"];
  function step(s,a,m){
    const t={...s,lanes:[...s.lanes]}, l=a.lane;
    switch(a.op){
      case "send": if((s.phase==="open"||m==="admit-after-freeze"&&s.phase==="frozen")&&s.mail==="empty")t.mail="queued";break;
      case "dispatch": if(["open","frozen","stopping"].includes(s.phase)&&s.mail==="queued")t.mail="running";break;
      case "finish": if(s.mail==="running")t.mail="done";break;
      case "freeze": if(s.phase==="open"&&s.rev===1)t.phase="frozen";break;
      case "publish": if(s.phase==="frozen"&&(!debt(s)||m==="publish-live")&&!s.unknown){t.rev=2;t.phase="open";t.lanes=[0,0,0];t.mail="empty";t.cancel=false;}break;
      case "abort": if(s.phase==="frozen"||m==="abort-after-stop"&&s.phase==="stopping")t.phase="open";break;
      case "stop": if(["open","frozen"].includes(s.phase)){t.phase="stopping";if(m==="drop-queued"&&s.mail==="queued")t.mail="done";}break;
      case "retire": if(s.phase==="stopping"&&(!debt(s)||m==="retire-live")&&!s.unknown)t.phase="retired";break;
      case "restart": if((s.phase==="retired"||m==="restart-early"&&s.phase==="stopping")&&s.epoch===1){Object.assign(t,initial,{epoch:2,lanes:[0,0,0]});}break;
      case "acquire": if(s.phase==="open"&&s.lanes[l]===0&&!s.unknown&&(m==="overlap-writer"||(l===2?!live(s):s.lanes[2]!==1)))t.lanes[l]=1;break;
      case "complete": if(s.lanes[l]===1&&(a.epoch===s.epoch||m==="stale-epoch")&&(a.rev===s.rev||m==="stale-revision")&&(a.origin===l||m==="foreign-lane")){t.lanes[l]=2;if(l===2)t.unknown=false;}break;
      case "cancel": if(s.lanes[2]===1){t.cancel=true;if(m==="cancel-releases")t.lanes[2]=2;}break;
      case "unknown": if(s.lanes[2]===1){t.unknown=true;if(m==="unknown-releases")t.lanes[2]=2;}break;
      default:throw Error(a.op);
    }return t;
  }
  function check(s,t,a){
    if(t.lanes[2]===1&&(t.lanes[0]===1||t.lanes[1]===1))return "writer exclusivity";
    if(t.unknown&&t.lanes[2]!==1)return "unknown device completion retains physical debt";
    if(t.phase==="retired"&&debt(t))return "no retirement with physical debt";
    if(s.rev!==t.rev&&s.epoch===t.epoch&&(debt(s)||s.phase!=="frozen"))return "publish requires frozen quiescence";
    if(s.epoch!==t.epoch&&(s.phase!=="retired"||debt(s)||s.unknown))return "restart requires retired incarnation";
    if(a.op==="send"&&s.phase!=="open"&&s.mail!==t.mail)return "closed admission";
    if(a.op==="stop"&&s.mail!==t.mail)return "STOP cannot silently discard queued mail";
    if(s.phase==="stopping"&&t.phase==="open"&&s.epoch===t.epoch)return "STOP is irreversible";
    if(a.op==="complete"&&(a.epoch!==s.epoch||a.rev!==s.rev||a.origin!==a.lane)&&key(s)!==key(t))return "exact completion identity";
    if(["cancel","unknown"].includes(a.op)&&key(s.lanes)!==key(t.lanes))return "request/uncertainty is not quiescence";
    if(a.op==="complete"&&s.lanes[a.lane]!==1&&key(s)!==key(t))return "duplicate completion";
    if(a.op==="acquire"&&s.phase!=="open"&&key(s)!==key(t))return "closed loan admission";
    return null;
  }
  const queue=[{s:initial,trace:[]}],seen=new Set([key(initial)]),killed={},coverage={concurrentReaders:false,freezeWithDeviceDebt:false,stopWithDeviceDebt:false,unknownAfterStop:false,upgrade:false,restart:false,queuedStop:false,restartedGpu:false};
  let edges=0;
  for(let i=0;i<queue.length;i++){
    const {s,trace}=queue[i];
    coverage.concurrentReaders ||= s.lanes[0]===1&&s.lanes[1]===1;
    coverage.freezeWithDeviceDebt ||= s.phase==="frozen"&&s.lanes[2]===1;
    coverage.stopWithDeviceDebt ||= s.phase==="stopping"&&s.lanes[2]===1;
    coverage.unknownAfterStop ||= s.phase==="stopping"&&s.unknown;
    coverage.upgrade ||= s.rev===2;
    coverage.restart ||= s.epoch===2;
    coverage.queuedStop ||= s.phase==="stopping"&&s.mail==="queued";
    coverage.restartedGpu ||= s.epoch===2&&s.rev===2&&s.lanes[2]===1;
    for(const a of actions){
      const t=step(s,a,"");edges++;
      const error=check(s,t,a);if(error)throw Error(JSON.stringify({error,trace:[...trace,a],s,t}));
      const k=key(t);if(!seen.has(k)){seen.add(k);queue.push({s:t,trace:[...trace,a]});}
      for(const m of mutants)if(!killed[m]){
        const bad=step(s,a,m),issue=check(s,bad,a);
        if(issue)killed[m]={issue,trace:[...trace,a]};
      }
    }
  }
  if(!Object.values(coverage).every(Boolean)||mutants.some(m=>!killed[m]))throw Error(JSON.stringify({coverage,killed:Object.keys(killed)}));
  return {classification:"BOUNDED_ABSTRACT_COMPOSITION_ONLY",states:seen.size,edges,coverage,mutationsKilled:Object.keys(killed).length,killed};
}
console.log(JSON.stringify(verifyActorLifecycleComposition(), null, 2));
