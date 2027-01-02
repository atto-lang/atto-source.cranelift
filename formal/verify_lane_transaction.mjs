// Two actors, two same-domain capacity-one lanes, two generations; abstract serialized transfer/release and snapshot retry.
// No implementation refinement, lock fairness or physical retirement proof.
function verify(){
 const N=2,C=1,L=2;
 const root={a:Array.from({length:N},()=>({p:0,g:0,l:0,m:0})),cursor:[0,0],snap:null};
 const key=JSON.stringify,work=[root],seen=new Set([key(root)]);
 let transitions=0,checks=0;const mutants={skipService:0,wrongLane:0,rejectMoved:0,ignoreGen:0};
 const check=x=>{checks++;if(!x)throw Error("invariant")};
 const used=(s,l)=>s.a.filter(a=>a.p===2&&a.l===l).length;
 function step(s,op,i,l,mut="none"){
  const n={a:s.a.map(a=>({...a})),cursor:s.cursor.slice(),snap:s.snap?{...s.snap}:null},a=n.a[i];
  function service(l){
   if(mut==="skipService")return;
   for(let k=0;k<N;k++){const j=(n.cursor[l]+k)%N,b=n.a[j];if(b.p===1&&b.l===l){b.p=2;b.g++;b.m=0;n.cursor[l]=(j+1)%N;return;}}
  }
  if(op==="enqueue"){if(a.p||a.g===2||used(n,l)===C)return s;a.p=2;a.g++;a.l=l;a.m=0;return n}
  if(op==="park"){if(a.p||a.g>=1)return s;a.p=3;a.g++;a.l=l;return n}
  if(op==="wake"){if(a.p!==3)return s;if(used(n,a.l)===C)a.p=1;else{a.p=2;a.g++;a.m=0}return n}
  if(op==="move"){if(a.p!==2||a.l===l||a.m===2||used(n,l)===C)return s;const from=a.l;a.l=l;a.m++;service(from);return n}
  if(op==="release"){if(a.p!==2||a.l!==l)return s;a.p=0;service(l);return n}
  if(op==="snapshot"){if(n.snap||!a.p)return s;n.snap={i,g:a.g,l:a.l};return n}
  if(op==="cancel"){
   const t=n.snap;if(!t||i!==t.i)return s;
   if(!a.p||a.g!==t.g&&mut!=="ignoreGen"){n.snap=null;return n}
   if(a.l!==t.l&&mut!=="wrongLane"){
    if(mut==="rejectMoved"){n.snap=null;return n}
    t.l=a.l;return n;
   }
   const was=a.p,old=a.l;a.p=0;n.snap=null;
   if(was===2)service(mut==="wrongLane"?t.l:old);return n;
  }
  return s;
 }
 function valid(s){return [0,1].every(l=>used(s,l)<=C&&(!s.a.some(a=>a.p===1&&a.l===l)||used(s,l)===C))&&s.a.every(a=>a.g<=2&&a.m<=2&&(a.p!==1||a.g<2))}
 for(let k=0;k<work.length;k++){
  const s=work[k];
  for(const op of ["enqueue","park","wake","move","release","snapshot","cancel"])for(let i=0;i<N;i++)for(let l=0;l<L;l++){
   const n=step(s,op,i,l);transitions++;check(valid(n));check(n.a.every((a,j)=>a.g>=s.a[j].g&&a.g<=s.a[j].g+1));
   if(op==="move"&&n!==s){check(n.a[i].g===s.a[i].g);check(n.a[i].m===s.a[i].m+1);check(n.a[i].l===l)}
   if(op==="cancel"&&s.snap?.i===i&&s.a[i].p&&s.a[i].g===s.snap.g&&s.a[i].l!==s.snap.l){check(n.snap?.l===s.a[i].l);check(key(n.a)===key(s.a));}
   if(op==="cancel"&&s.snap?.i===i&&s.a[i].g!==s.snap.g)check(key(n.a)===key(s.a));
   for(const m of Object.keys(mutants))if(key(step(s,op,i,l,m))!==key(n))mutants[m]++;
   const z=key(n);if(!seen.has(z)){seen.add(z);work.push(n)}
  }
 }
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"SERIALIZED_LANE_TRANSACTION_REFERENCE",states:seen.size,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
