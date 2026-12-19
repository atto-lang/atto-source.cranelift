// Independent serialized two-actor, two-lane model, generation cap two, queue capacity one.
// Adapter slot phases: idle, ready, running, armed, parked, pending = 0..5.
// Underlying queue and pending bits separately represented; no concurrent Rust refinement proof.
function verify(){
 const N=2,L=2,MAX=2,C=1;
 const root={s:Array.from({length:N},()=>({g:0,l:0,p:0,w:false,c:false})),a:Array.from({length:N},()=>({g:0,l:0,p:0,m:0})),q:[[],[]],bits:[0,0],cur:[0,0]};
 const key=JSON.stringify,work=[root],seen=new Set([key(root)]);
 let checks=0,transitions=0;const mutants={dropPending:0,premature:0,skipService:0,stale:0};
 const check=v=>{checks++;if(!v)throw Error("invariant")};
 function step(old,op,i,g,l,mut="none"){
  const n={s:old.s.map(x=>({...x})),a:old.a.map(x=>({...x})),q:old.q.map(x=>x.slice()),bits:old.bits.slice(),cur:old.cur.slice()};
  const s=n.s[i],a=n.a[i];
  function enqueue(j,k){
   const b=n.a[j];if(b.p||b.g===MAX||n.q[k].length===C)return false;
   b.g++;b.p=1;b.l=k;b.m=0;n.q[k].push(j);return true;
  }
  function service(k){
   if(mut==="skipService")return;
   let j=-1;for(let d=0;d<N;d++){const t=(n.cur[k]+d)%N;if(n.bits[k]&(1<<t)){j=t;break;}}
   if(j<0)return;
   if(!enqueue(j,k)){if(mut==="dropPending")n.bits[k]&=~(1<<j);return;}
   n.bits[k]&=~(1<<j);n.cur[k]=(j+1)%N;
   const b=n.s[j];b.g=n.a[j].g;b.p=1;b.w=false;
  }
  function pending(){n.bits[s.l]|=1<<i;s.p=5;service(s.l);}
  if(op==="enqueue"){if(s.p||n.bits[l]||!enqueue(i,l))return old;Object.assign(s,{g:a.g,l,p:1,w:false,c:false});return n;}
  if(op==="service"){service(l);return n;}
  if(!g||g!==s.g&&mut!=="stale")return old;
  if(op==="claim"){if(s.p!==1||s.l!==l||n.q[l][0]!==i)return old;n.q[l].shift();s.p=2;a.p=2;service(l);return n;}
  if(op==="transfer"){if(s.p!==1||s.l===l||a.m===2||n.bits[l]||n.q[l].length===C||n.q[s.l].at(-1)!==i)return old;const k=s.l;n.q[k].pop();n.q[l].push(i);a.l=l;s.l=l;a.m++;service(k);return n;}
  if(op==="arm"){if(s.p!==2||s.c||s.g===MAX)return old;s.p=3;return n;}
  if(op==="wake"){if(s.c||s.w||!(s.p===3||s.p===4))return old;s.w=true;if(s.p===4||mut==="premature"){if(mut==="premature"&&s.p===3)a.p=0;pending();}return n;}
  if(op==="retire"){if(s.p!==3||s.l!==l)return old;a.p=0;if(s.c){s.p=0;s.w=false;}else if(s.w)pending();else s.p=4;return n;}
  if(op==="complete"){if(!(s.p===2||s.p===3)||s.l!==l)return old;a.p=0;s.p=0;s.w=false;return n;}
  if(op==="cancel"){
   if(!s.p||s.c)return old;
   if(s.p===2||s.p===3){s.c=true;s.w=false;return n;}
   const released=s.p===1;if(released){n.q[s.l].splice(n.q[s.l].indexOf(i),1);a.p=0;}
   if(s.p===5)n.bits[s.l]&=~(1<<i);
   s.p=0;s.c=true;s.w=false;if(released)service(s.l);return n;
  }
  return old;
 }
 for(let k=0;k<work.length;k++){
  const s=work[k];
  for(const op of ["enqueue","claim","transfer","arm","wake","retire","complete","cancel","service"])for(let i=0;i<N;i++)for(let g=0;g<=MAX;g++)for(let l=0;l<L;l++){
   const n=step(s,op,i,g,l);transitions++;
   check(n.s.every((x,j)=>{const a=n.a[j];return x.g===a.g&&a.p===(x.p===1?1:x.p===2||x.p===3?2:0)&&(a.p===0||a.l===x.l);}));
   check(n.q.every((q,l)=>q.length<=C&&q.every(i=>n.a[i].p===1&&n.a[i].l===l))&&new Set(n.q.flat()).size===n.q.flat().length);
   check(n.a.every((a,j)=>(a.p===1)===n.q.flat().includes(j)&&a.m<=2));
   check(n.bits.every((m,l)=>m===n.s.reduce((acc,x,j)=>x.p===5&&x.l===l?acc|(1<<j):acc,0)&&(!m||n.q[l].length===C)));
   check(n.s.every(x=>x.g<=MAX&&(x.p!==5||x.w&&!x.c&&x.g<MAX)));
   check(op==="enqueue"||op==="service"||g===s.s[i].g||n===s);
   check(!(op==="wake"&&s.s[i].p===3)||n.s[i].p===3);
   for(const m of Object.keys(mutants))if(key(step(s,op,i,g,l,m))!==key(n))mutants[m]++;
   const z=key(n);if(!seen.has(z)){seen.add(z);work.push(n);}
  }
 }
 if(Object.values(mutants).some(x=>!x))throw Error("mutation not distinguished");
 return {scope:"SERIALIZED_ADAPTER_QUEUE_CORRESPONDENCE",states:seen.size,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
