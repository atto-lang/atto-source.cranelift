// Finite cooperating-publisher model: two writers, one pinned reader, one authority rotation.
// Abstract atomic rename and locks, no physical filesystem or crash durability refinement.
function checkPublicationModel() {
  // Two cooperating writers with immutable distinct images; a pinned reader.
  // Slot identity is an image ID, never a partial buffer. Rotations require no lease.
  const initial={epoch:0,slot:0,w:[0,0],lease:[-1,-1],lock:-1,pin:-1,pinEpoch:-1,slotEpoch:0,synced:[false,false],published:[false,false]};
  const key=s=>JSON.stringify(s);
  const actions=["lease","lock","write","sync","rename","finish","abort"];
  const assert=(c,m)=>{if(!c)throw Error(m)};
  function next(s,op,i,mutant){
    const n=JSON.parse(key(s));const phase=i>=0?s.w[i]:-1;
    if(op==="lease"&&phase===0){n.w[i]=1;n.lease[i]=s.epoch}
    else if(op==="lock"&&phase===1&&s.lock===-1){n.w[i]=2;n.lock=i}
    else if(op==="write"&&phase===2){n.w[i]=3;if(mutant==="visiblePartial"){n.slot=i+1;n.slotEpoch=s.lease[i]}}
    else if(op==="sync"&&phase===3){n.w[i]=4;n.synced[i]=true}
    else if(op==="rename"&&(phase===4||(mutant==="skipSync"&&phase===3))){n.w[i]=5;n.slot=i+1;n.slotEpoch=s.lease[i];n.published[i]=true}
    else if(op==="finish"&&phase===5){n.w[i]=6;n.lock=-1;n.lease[i]=-1}
    else if(op==="abort"&&phase>=1&&phase<=5){n.w[i]=6;if(s.lock===i)n.lock=-1;n.lease[i]=-1}
    else if(op==="rotate"&&s.epoch===0&&(s.lease.every(x=>x===-1)||mutant==="rotateLeased"))n.epoch=1;
    else if(op==="pin"&&s.pin===-1){n.pin=s.slot;n.pinEpoch=s.slotEpoch}
    else if(op==="read"&&s.pin!==-1){if(mutant==="reopenName"){n.pin=s.slot;n.pinEpoch=s.slotEpoch}}
    else return null;
    return n;
  }
  function validate(s,n,op,i){
    assert(n.lock===-1||[2,3,4,5].includes(n.w[n.lock]),"writer lock ownership");
    assert(n.w.filter(x=>x>=2&&x<=5).length<=1,"two concurrent publishers");
    if(n.slot>0){assert(n.synced[n.slot-1],"visible unsynced image");assert(n.published[n.slot-1],"visible unpublished image")}
    if(n.pin>0)assert(n.synced[n.pin-1]&&n.published[n.pin-1],"reader observed incomplete image");
    assert(n.lease.every(x=>x===-1||x===n.epoch),"lease crosses rotation");
    if(op==="read")assert(n.pin===s.pin&&n.pinEpoch===s.pinEpoch,"pinned read changed identity");
    if(op==="abort"&&s.w[i]<5)assert(n.slot===s.slot,"prepublication abort changed slot");
  }
  function explore(mutant){
    const seen=new Set([key(initial)]),q=[initial];let edges=0,reads=0,rotations=0,postRenameAborts=0;
    for(let k=0;k<q.length;k++){const s=q[k];for(const [op,i] of [...[0,1].flatMap(i=>actions.map(op=>[op,i])),["rotate",-1],["pin",-1],["read",-1]]){
      const n=next(s,op,i,mutant);if(!n)continue;edges++;validate(s,n,op,i);
      if(op==="read")reads++;if(op==="rotate")rotations++;if(op==="abort"&&s.w[i]===5)postRenameAborts++;
      const a=key(n);if(!seen.has(a)){seen.add(a);q.push(n)}
    }}
    assert(reads>0&&rotations>0&&postRenameAborts>0,"vacuous coverage");
    return {states:seen.size,edges,reads,rotations,postRenameAborts};
  }
  const result=explore("");const controls={};
  for(const m of ["visiblePartial","skipSync","rotateLeased","reopenName"]){try{explore(m)}catch(e){controls[m]=e.message}assert(Object.hasOwn(controls,m),"undetected mutant "+m)}
  return {...result,controls};
}
console.log(JSON.stringify(checkPublicationModel()));
