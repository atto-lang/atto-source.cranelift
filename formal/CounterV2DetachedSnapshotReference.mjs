// Counter V2 reference for #1669 / #1683. Run: node formal/CounterV2DetachedSnapshotReference.mjs
// Assumptions: ordered mailbox, exclusive update, checked addition, STOP after publication.
// This does not execute guest code or establish production compiler/runtime refinement.
import {readFileSync} from "node:fs";
import {createHash} from "node:crypto";
const corpus=JSON.parse(readFileSync(new URL("../contracts/actor-counter-identical-source-v1/corpus.json",import.meta.url),"utf8"));
const keys=Object.keys(corpus.sourceUnits).sort();
if(keys.length!==7||keys.join("|")!==Object.keys(corpus.sourceUnitBlobs).sort().join("|"))throw Error("fixture inventory mismatch");
for(const k of keys){
  const bytes=Buffer.from(corpus.sourceUnits[k],"utf8");
  const sha=createHash("sha1").update("blob "+bytes.length+"\0").update(bytes).digest("hex");
  if(sha!==corpus.sourceUnitBlobs[k])throw Error("fixture blob mismatch: "+k);
}
function verifyCounter(corpus) {
  // Reference-only: model an ordered mailbox and detached scalar snapshot.
  // The signed widths are explicit model parameters, not a compiler-width claim.
  const expected=corpus.expected;
  const src=corpus.sourceUnits["src/counter/receive.atto"];
  const tokens=["critical-write |s|","s.total = s.total + mail.value;","critical-read |s| -> s.total","self.send(snapshot);","if mail.value == 4","self.end();"];
  let last=-1;
  for(const token of tokens){const at=src.indexOf(token,last+1);if(at<0)throw Error("counter source changed: "+token);last=at;}
  function candidate(initial,inputs,width,mutant="") {
    const low=-(1n<<BigInt(width-1)),high=(1n<<BigInt(width-1))-1n;
    let total=initial, stopped=false, failed=false, liveLoan=false, unsafe=false;
    const outputs=[];
    for(const delta of inputs){
      if(failed||stopped&&mutant!=="ignoreStop")break;
      liveLoan=true;
      const old=total,sum=old+delta;
      if(sum<low||sum>high){
        if(mutant==="commitOverflow")total=BigInt.asIntN(width,sum);
        if(mutant==="publishOverflow")outputs.push(old);
        liveLoan=false;failed=true;break;
      }
      total=sum;liveLoan=false;
      liveLoan=true;
      const snapshot=mutant==="staleSnapshot"?old:total;
      if(mutant!=="sendInsideLoan")liveLoan=false;
      if(liveLoan)unsafe=true;
      outputs.push(snapshot);
      liveLoan=false;
      if(delta===4n)stopped=true;
    }
    return {total,outputs,stopped,failed,unsafe};
  }
  // Independent prefix oracle: find first overflow or STOP; fold only the admitted prefix.
  function oracle(initial,inputs,width){
    const low=-(2n**BigInt(width-1)),high=2n**BigInt(width-1)-1n;
    const prefix=inputs.map((_,i)=>inputs.slice(0,i+1).reduce((a,b)=>a+b,initial));
    const terminal=prefix.findIndex((sum,i)=>sum<low||sum>high||inputs[i]===4n);
    const cut=terminal<0?prefix.length:terminal;
    const failed=terminal>=0&&(prefix[terminal]<low||prefix[terminal]>high);
    const stopped=terminal>=0&&!failed;
    const outputs=prefix.slice(0,cut+(stopped?1:0));
    return {total:outputs.length?outputs[outputs.length-1]:initial,outputs,stopped,failed,unsafe:false};
  }
  const equal=(a,b)=>a.total===b.total&&a.stopped===b.stopped&&a.failed===b.failed&&a.unsafe===b.unsafe&&a.outputs.length===b.outputs.length&&a.outputs.every((v,i)=>v===b.outputs[i]);
  const names=["ignoreStop","commitOverflow","publishOverflow","staleSnapshot","sendInsideLoan"];
  const mutants=Object.fromEntries(names.map(x=>[x,0]));
  let cases=0,overflows=0,stops=0;
  for(const width of [32,64]){
    const min=-(1n<<BigInt(width-1)),max=(1n<<BigInt(width-1))-1n;
    const alphabet=[min,-4n,-1n,0n,1n,2n,3n,4n,max];
    function visit(initial,seq){
      const ref=oracle(initial,seq,width),got=candidate(initial,seq,width);
      if(!equal(ref,got))throw Error("reference disagreement");
      cases++;if(ref.failed)overflows++;if(ref.stopped)stops++;
      for(const name of names)if(!equal(ref,candidate(initial,seq,width,name)))mutants[name]++;
      if(seq.length<4)for(const d of alphabet)visit(initial,[...seq,d]);
    }
    for(const initial of [min,min+1n,-1n,0n,1n,max-1n,max])visit(initial,[]);
  }
  const fixture=candidate(0n,expected.messages.map(BigInt),64);
  if(fixture.outputs.join("|")!==expected.stdout||fixture.total!==BigInt(expected.actorStateFinal)||!fixture.stopped||fixture.failed)throw Error("fixture mismatch");
  if(cases!==103334||!overflows||!stops||Object.values(mutants).some(n=>!n))throw Error("vacuous or incomplete coverage");
  return {cases,overflows,stops,mutants,fixture:fixture.outputs.join("|"),scope:"finite ordered-mailbox reference; no compiler, runtime, concurrency, or backend refinement claim"};
}
console.log(JSON.stringify(verifyCounter(corpus)));
