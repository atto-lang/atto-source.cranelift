// Bounded admission rollback/queued-task authority model. Three epochs, one slot.
// Atomic trusted-carrier transitions; old queued callbacks may outlive rollback.
// Not actual scheduler, destructor, compiler or liveness proof.
function verifyAdmission(mutant="none") {
 const init={g:0,phase:"done",stage:0,turn:0,frame:0,pin:0,wake:0,receipt:0,ready:0,q:0,acq:0,rel:0,effects:0,bad:0};
 const key=s=>JSON.stringify(s);
 const todo=[{s:init,trace:[]}],seen=new Set([key(init)]);
 const counts={states:0,edges:0,failMask:0,orphan:0,old:0,wake:0,stop:0};
 function violation(s) {
   return s.bad || s.acq-s.rel!==s.pin || s.rel>s.acq ||
    (s.pin&&!s.frame)||(s.frame&&!s.turn)||(s.wake&&!s.pin)||
    (s.phase==="live"&&(!s.receipt||!s.pin||!s.wake||!s.frame))||
    (s.phase==="done"&&(s.turn||s.frame||s.pin||s.wake||s.receipt||s.ready))||
    // A claimed continuation must retain its DATA receipt through physical turn retirement.
    (s.phase==="claimed"&&s.turn&&!s.receipt)||
    (s.receipt&&s.phase!=="live"&&s.phase!=="claimed")||
    (s.ready&&s.phase!=="live"&&s.phase!=="claimed");
 }
 for(let i=0;i<todo.length;i++){
   const {s,trace}=todo[i];counts.states++;
   if(violation(s))return {mutant,trace};
   if(counts.states>200000)throw Error("model state budget");
   const add=(a,d)=>{counts.edges++;const next={...s,...d},k=key(next);if(!seen.has(k)){seen.add(k);todo.push({s:next,trace:[...trace,a]});}};
   if(s.phase==="done"&&s.g<3)add("new epoch",{g:s.g+1,phase:"admit",stage:0});
   if(s.phase==="admit"){
     counts.failMask|=1<<s.stage;
     add("deny stage "+s.stage,{phase:"rollback"});
     const step=[{turn:1},{frame:1},{pin:1,acq:s.acq+1},{wake:1},{q:s.q|(1<<(s.g-1))},{receipt:1,phase:"live"}][s.stage];
     add("admit stage "+s.stage,{...step,stage:s.stage+1});
   }
   if(s.phase==="done"||s.phase==="live"){
     for(let e=1;e<=3;e++)if(s.q&(1<<(e-1))){
       const current=e===s.g&&s.phase==="live"&&!!s.receipt;
       const authorized=(mutant==="omitReceipt"||s.phase==="live"&&!!s.receipt)&&(mutant==="omitEpoch"||e===s.g);
       if(!current){counts.orphan++;if(e!==s.g)counts.old++;}
       const repeat=(s.effects&(1<<(s.g-1)))!==0;
       add("dispatch epoch "+e,{q:s.q&~(1<<(e-1)),...(authorized?{ready:1,effects:s.effects|(1<<(s.g-1)),bad:!current||repeat?1:0}:{})});
     }
   }
   if(s.phase==="live"){
     counts.stop++;add("STOP claim",{phase:"claimed",ready:0});
     if(s.ready){counts.wake++;add("WAKE claim",{phase:"claimed",ready:0});}
   }
   if(s.phase==="rollback"||s.phase==="claimed"){
     if(s.wake)add("revoke wake",{wake:0});
     if(s.pin&&(!s.wake||mutant==="releaseBeforeRevoke"))add("settle pin",{pin:0,rel:s.rel+1});
     if(s.frame&&(!s.pin||mutant==="scrubPinned")&&!s.wake)add("retire frame",{frame:0});
     if(s.turn&&(!s.frame||mutant==="earlyTurn"))add("end turn",{turn:0});
     if(s.receipt&&(!s.turn||mutant==="earlyReceipt"))add("settle DATA",{receipt:0});
     if(!s.turn&&!s.frame&&!s.pin&&!s.receipt&&(!s.wake||mutant==="leakWake"))add("complete",{phase:"done",stage:0});
     if(mutant==="doubleRelease"&&!s.pin&&s.rel>0)add("replay settlement",{rel:s.rel+1});
   }
 }
 if(mutant!=="none")throw Error("mutant survived "+mutant);
 if(counts.failMask!==63||!counts.old||!counts.orphan||!counts.wake||!counts.stop)throw Error("insufficient coverage");
 return counts;
}
const good=verifyAdmission();
const controls=["omitReceipt","omitEpoch","releaseBeforeRevoke","scrubPinned","earlyReceipt","earlyTurn","doubleRelease"].map(verifyAdmission);
console.log(JSON.stringify({good,controls}));
