// Independent BigInt reference for two-level pending indexes; sparse boundary cases only, not Rust execution.
function verify(){
 const MAX=(1n<<64n)-1n;let cases=0,checks=0;
 const mutants={staleSummary:0,noWrap:0,wrongCommit:0};
 const check=v=>{checks++;if(!v)throw Error("invariant")};
 const low=x=>{let n=0;while((x&1n)===0n){x>>=1n;n++;}return n};
 function select(words,summary,cursor,mut="none"){
  if(!summary)return -1;
  const w=Math.floor(cursor/64),b=cursor%64,upper=words[w]&(MAX<<BigInt(b));
  if(upper)return w*64+low(upper);
  const later=w===63?0n:summary&(MAX<<BigInt(w+1));
  if(!later&&mut==="noWrap")return -1;
  const j=low(later||summary);return words[j]?j*64+low(words[j]):-2;
 }
 function commit(words,summary,cursor,id,mut="none"){
  const w=id>>6,bit=1n<<BigInt(id%64);
  if((words[w]&bit)===0n||(mut!=="wrongCommit"&&select(words,summary,cursor)!==id))return null;
  const copy=words.slice();copy[w]&=~bit;
  const nextSummary=copy[w]===0n&&mut!=="staleSummary"?summary&~(1n<<BigInt(w)):summary;
  return {words:copy,summary:nextSummary,cursor:(id+1)%(words.length*64)};
 }
 const consistent=s=>s.words.every((v,j)=>Boolean(v)===Boolean(s.summary&(1n<<BigInt(j))));
 for(const W of [1,2,3,8,32,64]){
  const N=W*64,ids=Array.from({length:W},(_,w)=>[w*64,w*64+63]).flat();
  for(const a of ids)for(const b of ids){
   const words=Array(W).fill(0n);let summary=0n;
   for(const i of [a,b]){words[i>>6]|=1n<<BigInt(i%64);summary|=1n<<BigInt(i>>6)}
   for(const cursor of [0,a,(a+1)%N,b,(b+1)%N,N-1]){
    const expected=[a,b].sort((x,y)=>(x-cursor+N)%N-(y-cursor+N)%N)[0];
    const id=select(words,summary,cursor);cases++;check(id===expected);
    check(id>=0&&id<N);
    if(select(words,summary,cursor,"noWrap")!==id)mutants.noWrap++;
    const next=commit(words,summary,cursor,id);
    check(next!==null&&consistent(next));
    check(next.cursor===(id+1)%N&&(next.words[id>>6]&(1n<<BigInt(id%64)))===0n);
    if(!consistent(commit(words,summary,cursor,id,"staleSummary")))mutants.staleSummary++;
    if(a!==b){const other=id===a?b:a;check(commit(words,summary,cursor,other)===null);if(commit(words,summary,cursor,other,"wrongCommit")!==null)mutants.wrongCommit++;}
   }
  }
 }
 if(Object.values(mutants).some(v=>!v))throw Error("mutant survived");
 return {scope:"HIERARCHICAL_SPARSE_BOUNDARY_REFERENCE",cases,checks,mutants}
}
console.log(JSON.stringify(verify()));
