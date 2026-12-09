// Serialized one-lane reference; pending/ready/idle abstracted, no generation or physical retirement refinement.
// Release and service are one atomic operation. Conditional on continued capacity releases.
function verify(){
 let states=0,transitions=0,checks=0;const mutants={releaseWithoutService:0,resetCursor:0};const check=x=>{checks++;if(!x)throw Error("invariant")};
 for(let n=2;n<=6;n++)for(let cap=1;cap<=Math.min(n,2);cap++){
  const root={p:Array(n).fill(0),cursor:0},work=[root],seen=new Set([JSON.stringify(root)]);
  const used=s=>s.p.filter(v=>v===2).length;
  const distance=(s,i)=>(i-s.cursor+n)%n+1;
  function step(s,op,i,mut="none"){
   const a={p:s.p.slice(),cursor:s.cursor};
   if(op==="arrive"||op==="wake"){
    if(s.p[i]!==0)return s;
    if(used(s)<cap)a.p[i]=2;
    else if(op==="wake")a.p[i]=1;
    else return s;
   }else{
    if(s.p[i]===0)return s;
    a.p[i]=0;
    if(s.p[i]===2&&mut!=="releaseWithoutService"){
     if(mut==="resetCursor")a.cursor=0;
     for(let k=0;k<n;k++){
      const j=a.cursor;a.cursor=(j+1)%n;
      if(a.p[j]===1){a.p[j]=2;break;}
     }
    }
   }
   return a;
  }
  for(let k=0;k<work.length;k++){const s=work[k];for(const op of ["arrive","wake","release"])for(let i=0;i<n;i++){
   const a=step(s,op,i);transitions++;
   check(used(a)<=cap);
   check(!a.p.includes(1)||used(a)===cap);
   check(a.cursor>=0&&a.cursor<n);
   check(op!=="arrive"||!s.p.includes(1)||a===s);
   for(let j=0;j<n;j++)if(s.p[j]===1&&a.p[j]===1){
    check(op!=="release"||s.p[i]!==2||distance(a,j)<distance(s,j));
    check(op==="release"&&s.p[i]===2||distance(a,j)===distance(s,j));
   }
   for(const m of Object.keys(mutants))if(JSON.stringify(step(s,op,i,m))!==JSON.stringify(a))mutants[m]++;
   const key=JSON.stringify(a);if(!seen.has(key)){seen.add(key);work.push(a)}
  }}states+=seen.size;
 }
 if(Object.values(mutants).some(x=>!x))throw Error("mutant survived");
 return {scope:"SERIALIZED_PENDING_PRIORITY_BOUND",states,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
