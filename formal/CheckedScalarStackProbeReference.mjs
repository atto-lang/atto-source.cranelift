// Backend-neutral reference, not a production compiler qualification.
// Run: node formal/CheckedScalarStackProbeReference.mjs
function build(){
 const lo=-(1n<<63n),hi=(1n<<63n)-1n,sentinel=123456789n;
 const values=[lo,lo+1n,-256n,-1n,0n,1n,255n,256n,hi-256n,hi-255n,hi-254n,hi-1n,hi];
 const fits=x=>x>=lo&&x<=hi;
 const ok=x=>({status:0,out:String(x)}),trap=()=>({status:70,out:String(sentinel)});
 const chain=x=>{for(let i=0;i<255;i++){x+=1n;if(!fits(x))return trap()}return ok(x)};
 const branch=(x,y)=>{const s=x+y;if(!fits(s))return trap();const a=x===y?y:s,b=x===y?x:y;const v=a-b;return fits(v)?ok(v):trap()};
 const eq=(a,b)=>a.status===b.status&&a.out===b.out;
 const mutants=[0,0,0];const cases=[];
 for(const x of values){
  const actual=chain(x),expected=fits(x+255n)?ok(x+255n):trap();
  if(!eq(actual,expected))throw Error("chain disagreement");
  if(!eq(actual,ok(BigInt.asIntN(64,x+255n))))mutants[0]++;
  if(!eq(actual,actual.status?{status:70,out:"0"}:actual))mutants[2]++;
  cases.push({probe:"chain",inputs:[String(x)],...actual});
  for(const y of values){
   const actual=branch(x,y),expected=fits(x+y)?ok(x===y?0n:x):trap();
   if(!eq(actual,expected))throw Error("branch disagreement");
   if(!eq(actual,ok(x===y?0n:x)))mutants[1]++;
   if(!eq(actual,actual.status?{status:70,out:"0"}:actual))mutants[2]++;
   cases.push({probe:"branch",inputs:[String(x),String(y)],...actual});
  }
 }
 const traps=cases.filter(x=>x.status===70).length;
 if(cases.length!==182||traps!==54||mutants.some(x=>x===0))throw Error("coverage");
 return {schema:"checked-scalar-stack-probes-v1",scope:"reference-only",initialOutput:String(sentinel),cases,mutants};
}
const result=build();
console.log(JSON.stringify(result));
