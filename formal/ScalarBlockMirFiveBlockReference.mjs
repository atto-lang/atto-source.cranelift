// Independent finite reference: five ordered forward-only blocks.
// Explicit path enumeration versus reverse-DAG cost and forward reachability.
// No production verifier or native-lowering correspondence claimed.
const n=5;
const counts={configurations:0,accepted:0,rejected:0,paths:0,mutants:{sum:0,omitTerminator:0,omitInvocation:0,ignoreUnreachable:0}};
const opts=Array.from({length:n},(_,i)=>{const a=[[]];for(let j=i+1;j<n;j++){a.push([j]);for(let k=i+1;k<n;k++)a.push([j,k])}return a});
function check(edges){
 const seen=new Set(),paths=[];
 function enumerate(i,p){const q=[...p,i];seen.add(i);if(!edges[i].length)paths.push(q);else for(const e of edges[i])enumerate(e,q)}
 enumerate(0,[]);
 for(let mask=0;mask<32;mask++){
  counts.configurations++;counts.paths+=paths.length;
  const cost=Array.from({length:n},(_,i)=>1+((mask>>i)&1));
  const w=Array(n).fill(0),sum=Array(n).fill(0),reach=Array(n).fill(false);reach[0]=true;
  for(let i=0;i<n;i++)if(reach[i])for(const j of edges[i])reach[j]=true;
  for(let i=n-1;i>=0;i--){w[i]=cost[i]+Math.max(0,...edges[i].map(j=>w[j]));sum[i]=cost[i]+edges[i].reduce((s,j)=>s+sum[j],0)}
  const oracle=Math.max(...paths.map(p=>1+p.reduce((s,j)=>s+cost[j],0)));
  if(1+w[0]!==oracle||reach.every(Boolean)!==(seen.size===n))throw Error("reference mismatch");
  if(seen.size===n){counts.accepted++;if(1+sum[0]!==oracle)counts.mutants.sum++;if(Math.max(...paths.map(p=>1+p.reduce((s,j)=>s+cost[j]-1,0)))!==oracle)counts.mutants.omitTerminator++;if(w[0]!==oracle)counts.mutants.omitInvocation++}
  else{counts.rejected++;counts.mutants.ignoreUnreachable++}
 }
}
function go(e){if(e.length===n)check(e);else for(const x of opts[e.length])go([...e,x])}
go([]);
const expected={configurations:183456,accepted:30464,rejected:152992,paths:515904,mutants:{sum:30432,omitTerminator:30464,omitInvocation:30464,ignoreUnreachable:152992}};
if(JSON.stringify(counts)!==JSON.stringify(expected))throw Error("inventory mismatch");
console.log(JSON.stringify(counts));
