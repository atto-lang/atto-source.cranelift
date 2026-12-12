// Independent finite reference for simultaneous SSA block-edge binding.
// Three source values in {-1,0,1}, target arity 1..3, all ordered source-index vectors.
// This is an abstract obligation for future lowering, not production emitter refinement.
const vals=[-1,0,1]; let cases=0, swaps=0, mutantMismatch=0;
for(const a of vals)for(const b of vals)for(const c of vals){
 const src=[a,b,c];
 for(let n=1;n<=3;n++)for(let code=0;code<3**n;code++){
  let k=code; const refs=Array.from({length:n},()=>{const r=k%3;k=Math.floor(k/3);return r});
  const expected=refs.map(r=>src[r]);const scratch=src.slice();
  for(let i=0;i<n;i++)scratch[i]=scratch[refs[i]];
  const staged=[]; for(const r of refs)staged.push(src[r]); const dst=staged.slice();
  if(JSON.stringify(dst)!==JSON.stringify(expected))throw Error("mismatch");
  cases++;if(refs.length===2&&refs[0]===1&&refs[1]===0)swaps++;
  if(JSON.stringify(scratch.slice(0,n))!==JSON.stringify(expected))mutantMismatch++;
 }
}
if(cases!==1053||swaps!==27||mutantMismatch!==294)throw Error("unexpected inventory");
console.log(JSON.stringify({cases,swaps,mutantMismatch}));
