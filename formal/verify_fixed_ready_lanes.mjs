// Independent serialized bounded model; not Rust execution or concurrent refinement.
function verify(){
 const A=2,L=3,C=1,domains=[0,0,1],limits=[0,1,2,4];let states=0,transitions=0,checks=0;const mutants={stale:0,domain:0,spend:0,unbounded:0};const assert=x=>{checks++;if(!x)throw Error("invariant")};
 const initial=()=>({a:Array.from({length:A},()=>({g:0,p:0,l:0,m:0})),q:Array.from({length:L},()=>[])});
 function step(s,op,i,g,l,limit,mut="none"){
  const a=s.a[i];const n={a:s.a.map(x=>({...x})),q:s.q.map(x=>x.slice())};const b=n.a[i];
  if(op==="enqueue"){if(a.p||a.g===2||s.q[l].length===C)return s;Object.assign(b,{g:a.g+1,p:1,l,m:0});n.q[l].push(i);return n}
  if(!g||g!==a.g&&mut!=="stale")return s;
  if(op==="finish"){if(a.p!==2||a.l!==l)return s;b.p=0;return n}
  if(a.p!==1)return s;
  const src=n.q[a.l],dst=n.q[l];
  if(op==="transfer"){
   if(l===a.l||domains[l]!==domains[a.l]&&mut!=="domain"||a.m>=limit&&mut!=="unbounded"||src.at(-1)!==i||dst.length===C){
    if(mut==="spend"&&a.m<limit){b.m++;return n}return s;
   }
   src.pop();dst.push(i);b.l=l;b.m++;return n;
  }
  if(op==="claim"){if(a.l!==l||src[0]!==i)return s;src.shift();b.p=2;return n}
  src.splice(src.indexOf(i),1);b.p=0;return n;
 }
 for(const limit of limits){
  const root=initial(),seen=new Set([JSON.stringify(root)]),work=[root];
  for(let k=0;k<work.length;k++){const s=work[k];
   for(const op of ["enqueue","transfer","claim","cancel","finish"])for(let i=0;i<A;i++)for(let g=0;g<=2;g++)for(let l=0;l<L;l++){
    const n=step(s,op,i,g,l,limit),a=s.a[i],b=n.a[i];transitions++;
    assert(n.q.every(q=>q.length<=C)&&new Set(n.q.flat()).size===n.q.flat().length);
    assert(n.a.every((x,j)=>x.p===1?n.q[x.l].includes(j):!n.q.flat().includes(j)));
    assert(n.a.every(x=>x.m<=limit&&x.g<=2));
    assert(n===s||op==="enqueue"||g===a.g);
    assert(n===s||op!=="transfer"||b.g===a.g&&b.m===a.m+1&&domains[b.l]===domains[a.l]&&n.q.flat().length===s.q.flat().length);
    assert(n===s||op!=="enqueue"||b.g===a.g+1&&b.m===0);
    assert(JSON.stringify(s.a[1-i])===JSON.stringify(n.a[1-i]));
    for(const m of Object.keys(mutants))if(JSON.stringify(step(s,op,i,g,l,limit,m))!==JSON.stringify(n))mutants[m]++;
    const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);work.push(n)}
   }
  }states+=seen.size;
 }
 if(Object.values(mutants).some(x=>x===0))throw Error("mutant survived");
 return {scope:"SERIALIZED_FIXED_LANES_REFERENCE_ONLY",limits,states,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
