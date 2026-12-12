// Independent bounded vector oracle; not a runtime refinement proof.
function audit(mut="",maxN=3,maxM=3,maxA=3,maxC=2){
  let profiles=0,states=0,edges=0,peak=0,returnedWithSiblingDebt=0,allReturnedLive=0;
  const req=(b,m)=>{if(!b)throw Error(m)};
  function* vec(n,bounds,total,prefix=[]){if(n===0){yield prefix;return;}for(let i=0;i<=Math.min(bounds[0],total);i++)yield*vec(n-1,bounds.slice(1),total-i,[...prefix,i]);}
  const sum=a=>a.reduce((s,x)=>s+x,0);
  for(let N=1;N<=maxN;N++)for(let M=1;M<=maxM;M++)for(let A=0;A<=maxA;A++)for(let C=1;C<=maxC;C++)for(let variant=0;variant<2;variant++){
    const caps=Array.from({length:M},(_,i)=>1+(i+variant)%2),K=sum(caps),bound=A+Math.min(A,K)+2*C+N*(M+1);
    profiles++;let high=0;const seen=new Map();
    const rank=s=>2*sum(s.q)+s.r+sum(s.d)+s.w+s.p+N*(M+1)-sum(s.c);
    const valid=s=>s.q.every((x,i)=>x>=0&&x<=caps[i])&&s.d.every(x=>x>=0)&&s.c.every((x,i)=>x>=0&&x<=M+1&&(x!==M+1||s.d[i]===0)&&s.q.every((q,k)=>q===0||x<=k))&&s.r>=0&&s.p>=0&&s.w>=s.r+s.p&&s.w<=C&&sum(s.q)+sum(s.d)+s.r<=A;
    function dfs(s){
      const key=[...s.q,...s.d,...s.c,s.r,s.w,s.p].join(",");if(seen.has(key))return seen.get(key);
      req(valid(s),"invalid state");states++;const R=rank(s);high=Math.max(high,R);peak=Math.max(peak,R);
      if(s.c.some((c,i)=>c===M+1&&s.d.some((d,j)=>i!==j&&d>0)))returnedWithSiblingDebt++;
      if(s.c.every(c=>c===M+1)&&s.w>0)allReturnedLive++;
      let longest=0;
      function edge(name,edit,claim=false){
        const t={q:s.q.slice(),d:s.d.slice(),c:s.c.slice(),r:s.r,w:s.w,p:s.p};edit(t);edges++;
        req(valid(t),"invalid successor "+name);req(rank(t)===R-(claim?2:1),"rank delta "+name);longest=Math.max(longest,1+dfs(t));
      }
      for(let k=0;k<M;k++)if(s.q[k]>0&&(s.p>0||mut==="unchecked-claim"))edge("claim",t=>{t.q[k]--;t.r++;t.p--;},true);
      for(let i=0;i<N;i++){const c=s.c[i];if(c<M&&s.q[c]>0)edge("remove",t=>{t.q[c]--;t.d[i]++;});
        if(s.d[i]>0)edge("settle",t=>{t.d[mut==="foreign-settle"&&N>1?(i+1)%N:i]--;});
        if(c<M&&(s.q[c]===0||mut==="skip-queue"))edge("advance",t=>{t.c[i]++;});
        if(c===M&&(s.d[i]===0||mut==="early-return"))edge("return",t=>{t.c[i]++;});}
      if(s.r>0)edge("finish",t=>{t.r--;});if(s.p>0)edge("abandon",t=>{t.p--;});if(s.w>s.r+s.p)edge("exit",t=>{t.w--;});
      req(longest===R,"longest path not rank "+key);seen.set(key,longest);return longest;
    }
    for(const q of vec(M,caps,A))for(const d of vec(N,Array(N).fill(A),A-sum(q)))for(let r=0;r<=Math.min(C,A-sum(q)-sum(d));r++)for(let w=r;w<=C;w++)for(let p=0;p<=w-r;p++)for(const c of vec(N,Array(N).fill(M+1),N*(M+1))){
      const s={q,d,c,r,w,p};if(valid(s))dfs(s);
    }
    req(high===bound,"bound not tight");
  }
  return{profiles,states,edges,peak,returnedWithSiblingDebt,allReturnedLive};
}
const result=audit();
const expected={"profiles":144,"states":166496,"edges":710874,"peak":22,"returnedWithSiblingDebt":36306,"allReturnedLive":756};
if(JSON.stringify(result)!==JSON.stringify(expected))throw Error('enumeration census changed');
for(const m of ["unchecked-claim","foreign-settle","skip-queue","early-return"]){let caught=false;try{audit(m,2,2,2,1)}catch(e){if(!/invalid successor|rank delta|longest path/.test(String(e)))throw e;caught=true;}if(!caught)throw Error('mutant survived '+m);console.log('PARAMETRIC_STOP_MUTANT_DETECTED',m);}
console.log('PARAMETRIC_STOP_MODEL_PASS',JSON.stringify(result));
