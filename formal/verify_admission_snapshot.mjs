// Bounded abstract two-lane lock protocol; writer mutations need lane gates.
// One-shot writers and snapshot; not a mechanically extracted implementation proof.
function verify(){
 const run=(mode)=>{
  const programs=[
   mode==="omitHigh"?["a0","r0","r1","u0"]:["a0","a1","r0","r1","u1","u0"],
   ["a0","w0","u0"],["a1","w1","u1"],
   mode==="reverse"?["a1","a0","w01","u0","u1"]:["a0","a1","w01","u1","u0"]
  ];
  const initial={pc:[0,0,0,0],owner:[-1,-1],value:[0,0],capture:[-1,-1],bad:false};
  const key=JSON.stringify,seen=new Set([key(initial)]),work=[initial];let edges=0,deadlocks=0,bad=0,complete=0;
  for(let k=0;k<work.length;k++){
   const s=work[k];if(s.bad)bad++;
   let moves=0;
   for(let i=0;i<programs.length;i++){
    const op=programs[i][s.pc[i]];if(!op)continue;
    const n={pc:s.pc.slice(),owner:s.owner.slice(),value:s.value.slice(),capture:s.capture.slice(),bad:s.bad};
    const l=Number(op[1]);
    if(op[0]==="a"){if(n.owner[l]!==-1)continue;n.owner[l]=i;}
    else if(op[0]==="u"){if(n.owner[l]!==i)throw Error("release");n.owner[l]=-1;}
    else if(op[0]==="r"){if(n.owner[0]!==0||n.owner[1]!==0)n.bad=true;n.capture[l]=n.value[l];}
    else if(op[0]==="w"){
      const ls=op==="w01"?[0,1]:[l];
      if(ls.some(j=>n.owner[j]!==i))throw Error("write without gate");
      if(s.pc[0]>programs[0].indexOf("r0")&&s.pc[0]<=programs[0].indexOf("r1"))n.bad=true;
      for(const j of ls)n.value[j]++;
    }
    n.pc[i]++;moves++;edges++;const z=key(n);if(!seen.has(z)){seen.add(z);work.push(n)}
   }
   if(!moves){if(s.pc.every((p,i)=>p===programs[i].length))complete++;else deadlocks++;}
  }
  return {states:seen.size,edges,deadlocks,bad,complete};
 };
 const good=run("none"),omitHigh=run("omitHigh"),reverse=run("reverse");
 if(good.bad||good.deadlocks||!good.complete||!omitHigh.bad||!reverse.deadlocks)throw Error("negative control");
 return {scope:"ABSTRACT_ALL_GATE_SNAPSHOT_INTERLEAVINGS",good,omitHigh,reverse};
}
console.log(JSON.stringify(verify()));
