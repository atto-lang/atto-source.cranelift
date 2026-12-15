// One modeled actor, two same-domain capacity-one lanes with abstract external occupancy.
// Serialized transitions; no proof of physical retirement, retry fairness or runtime refinement.
function verify() {
  const initial={phase:"idle",g:0,lane:0,notified:false,cancelled:false,moves:0,blocked:[false,false]};
  const limit=3;
  function step(s,op,g,l,mut="none"){
    const n={...s,blocked:s.blocked.slice()};
    function publish(){
      if(n.blocked[n.lane]){
        if(mut==="dropFull"){n.phase="parked";n.notified=false;}
        return false;
      }
      if(n.g===limit)return false;
      n.g++;n.phase="ready";n.notified=false;n.moves=0;return true;
    }
    if(op==="block"){if(s.blocked[l]||s.phase==="ready"&&s.lane===l)return s;n.blocked[l]=true;return n;}
    if(op==="unblock"){if(!s.blocked[l])return s;n.blocked[l]=false;return n;}
    if(op==="enqueue"){if(s.phase!=="idle"||s.g===limit||s.blocked[l])return s;Object.assign(n,{phase:"ready",g:s.g+1,lane:l,notified:false,cancelled:false,moves:0});return n;}
    if(!g||g!==s.g&&mut!=="stale")return s;
    if(op==="claim"){if(s.phase!=="ready"||s.lane!==l)return s;n.phase="running";return n;}
    if(op==="transfer"){if(s.phase!=="ready"||s.lane===l||s.blocked[l]||s.moves===2)return s;n.lane=l;n.moves++;return n;}
    if(op==="arm"){if(s.phase!=="running"||s.cancelled||s.g===limit)return s;n.phase="armed";return n;}
    if(op==="wake"){
      if(s.cancelled||s.notified||!["armed","parked"].includes(s.phase))return s;
      if(s.phase==="armed"&&mut==="dropEarly")return s;
      n.notified=true;
      if(s.phase==="parked"||mut==="earlyReady"){n.phase="pending";publish();}
      return n;
    }
    if(op==="retire"){
      if(s.phase!=="armed"||s.lane!==l)return s;
      if(s.cancelled&&mut!=="ignoreCancel"){n.phase="idle";n.notified=false;return n;}
      n.phase=s.notified?"pending":"parked";if(n.phase==="pending")publish();return n;
    }
    if(op==="retry"){if(s.phase!=="pending")return s;return publish()?n:mut==="dropFull"?n:s;}
    if(op==="cancel"){
      if(s.phase==="idle"||s.cancelled)return s;
      n.cancelled=true;n.notified=false;
      if(!["running","armed"].includes(s.phase))n.phase="idle";
      return n;
    }
    if(op==="complete"){if(!["running","armed"].includes(s.phase)||s.lane!==l)return s;n.phase="idle";n.notified=false;return n;}
    return s;
  }
  const work=[initial],seen=new Set([JSON.stringify(initial)]);
  let transitions=0,checks=0;const mutants={dropFull:0,dropEarly:0,earlyReady:0,ignoreCancel:0,stale:0};
  const check=x=>{checks++;if(!x)throw Error("invariant")};
  for(let k=0;k<work.length;k++){
    const s=work[k];
    for(const op of ["block","unblock","enqueue","claim","transfer","arm","wake","retire","retry","cancel","complete"])for(let g=0;g<=limit;g++)for(let l=0;l<2;l++){
      const n=step(s,op,g,l);transitions++;
      check(n.g>=s.g&&n.g<=limit&&n.g<=s.g+1);
      check(n.phase!=="ready"||!n.blocked[n.lane]&&!n.notified&&!n.cancelled);
      check(n.phase!=="pending"||n.notified&&!n.cancelled);
      check(!n.notified||["armed","pending"].includes(n.phase));
      check(n===s||["block","unblock","enqueue"].includes(op)||g===s.g);
      check(n.g===s.g||n.phase==="ready"&&["enqueue","wake","retire","retry"].includes(op)&&n.moves===0);
      check(!(op==="wake"&&s.phase==="armed")||n.phase==="armed"&&n.g===s.g);
      check(!(op==="retry"&&s.phase==="pending"&&s.blocked[s.lane])||n===s);
      check(!(op==="retire"&&s.phase==="armed"&&s.cancelled&&g===s.g&&l===s.lane)||n.phase==="idle");
      check(!(op==="wake"&&s.phase==="parked"&&g===s.g&&g>0&&s.blocked[s.lane])||n.phase==="pending"&&n.notified);
      check(n.moves>=0&&n.moves<=2);
      for(const m of Object.keys(mutants))if(JSON.stringify(step(s,op,g,l,m))!==JSON.stringify(n))mutants[m]++;
      const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);work.push(n);}
    }
  }
  if(Object.values(mutants).some(x=>!x))throw Error("mutation survived");
  return {scope:"SERIALIZED_WAKE_QUEUE_BRIDGE_ONLY",states:seen.size,transitions,checks,mutants};
}
console.log(JSON.stringify(verify()));
