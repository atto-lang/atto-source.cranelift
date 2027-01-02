// Abstract pending membership and circular selection. Two actors, two capacity-one lanes, bounded generations; selection exhaustive up to eight actors. No concurrent refinement claim.
function verify(){
  const N=2,L=2,limit=3;
  const root={a:Array.from({length:N},()=>({p:0,g:0,l:0})),mask:[0,0],cursor:[0,0]};
  const key=JSON.stringify,work=[root],seen=new Set([key(root)]);
  let states=0,transitions=0,checks=0,selectionCases=0,selectionChecks=0;
  const mutants={omitMark:0,omitClear:0,dropBlocked:0,ignoreGeneration:0};
  const check=v=>{checks++;if(!v)throw Error("state invariant")};
  const count=(s,l)=>s.a.filter(a=>a.p===3&&a.l===l).length;
  function select(mask,c,n){
    const upper=mask&(~0<<c),v=upper||mask;
    return v?31-Math.clz32(v&-v):-1;
  }
  for(let n=1;n<=8;n++)for(let mask=0;mask<(1<<n);mask++)for(let c=0;c<n;c++){
    let expected=-1;
    for(let k=0;k<n;k++){const id=(c+k)%n;if(mask&(1<<id)){expected=id;break}}
    const id=select(mask,c,n);selectionCases++;
    if(id!==expected)throw Error("circular selection");selectionChecks++;
    if(id>=0){
      const nextMask=mask&~(1<<id),nextCursor=(id+1)%n;
      if((mask^nextMask)!==(1<<id)||nextCursor<0||nextCursor>=n)throw Error("single removal");
      selectionChecks++;
    }
  }
  function step(s,op,i,g,l,mut="none"){
    const n={a:s.a.map(a=>({...a})),mask:s.mask.slice(),cursor:s.cursor.slice()},a=n.a[i];
    function publish(j){
      const b=n.a[j],k=b.l;
      if(count(n,k)===1||b.g===limit){
        if(mut==="dropBlocked")n.mask[k]&=~(1<<j);
        return false;
      }
      if(mut!=="omitClear")n.mask[k]&=~(1<<j);
      b.p=3;b.g++;return true;
    }
    function service(k){
      const j=select(n.mask[k],n.cursor[k],N);
      if(j>=0&&n.a[j].p===2&&n.a[j].l===k&&publish(j))n.cursor[k]=(j+1)%N;
    }
    if(op==="park"){
      if(a.p!==0||a.g>=limit-1)return s;
      a.p=1;a.g++;a.l=l;return n;
    }
    if(op==="enqueue"){
      if(a.p!==0||a.g===limit||count(n,l)===1)return s;
      a.p=3;a.g++;a.l=l;return n;
    }
    if(op==="service"){service(l);return n;}
    if(!g||g!==a.g&&mut!=="ignoreGeneration")return s;
    if(op==="wake"){
      if(a.p!==1)return s;
      a.p=2;if(mut!=="omitMark")n.mask[a.l]|=1<<i;
      publish(i);return n;
    }
    if(op==="cancel"){
      if(a.p!==1&&a.p!==2)return s;
      if(a.p===2&&mut!=="omitClear")n.mask[a.l]&=~(1<<i);
      a.p=0;return n;
    }
    if(op==="release"){
      if(a.p!==3||a.l!==l)return s;
      a.p=0;service(l);return n;
    }
    return s;
  }
  function valid(s){
    for(let l=0;l<L;l++){
      let m=0;for(let i=0;i<N;i++)if(s.a[i].p===2&&s.a[i].l===l)m|=1<<i;
      if(m!==s.mask[l]||count(s,l)>1||s.cursor[l]<0||s.cursor[l]>=N)return false;
      if(m&&count(s,l)!==1)return false;
    }
    return s.a.every(a=>a.g>=0&&a.g<=limit&&(a.p===0||a.g>0)&&(a.p!==2||a.g<limit));
  }
  for(let k=0;k<work.length;k++){
    const s=work[k];states++;
    for(const op of ["park","enqueue","wake","cancel","release","service"])for(let i=0;i<N;i++)for(let g=0;g<=limit;g++)for(let l=0;l<L;l++){
      const n=step(s,op,i,g,l);transitions++;
      check(valid(n));
      check(n.a.every((a,j)=>a.g>=s.a[j].g&&a.g<=s.a[j].g+1));
      check(["park","enqueue","service"].includes(op)||g===s.a[i].g||key(n)===key(s));
      if(op==="service"&&count(s,l)===1)check(key(n)===key(s));
      for(const m of Object.keys(mutants))if(key(step(s,op,i,g,l,m))!==key(n))mutants[m]++;
      const z=key(n);if(!seen.has(z)){seen.add(z);work.push(n);}
    }
  }
  if(Object.values(mutants).some(v=>!v))throw Error("mutant survived");
  return {scope:"SERIALIZED_PENDING_INDEX_REFERENCE",states,transitions,checks,selectionCases,selectionChecks,mutants};
}
console.log(JSON.stringify(verify()));
