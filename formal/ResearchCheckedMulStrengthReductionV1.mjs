// Research draft: Check guarded multiplication strength reduction at signed boundaries
// Translation validation for a small signed integer slice; complements scalar MIR proofs, not actual Cranelift codegen validation.
// Host-only finite oracle; NOT guest/compiler/runtime evidence or a general proof.
// Run: node formal/ResearchCheckedMulStrengthReductionV1.mjs
(function suite(){
 const check=(v,m)=>{if(!v)throw Error(m)};
 const lo=-128,hi=127,checked=x=>x<lo||x>hi?null:x;
 const ref=x=>checked(x*8);
 const staged=x=>{let n=x;for(let i=0;i<3;i++){n=checked(n+n);if(n===null)return null;}return n;};
 let failures=0,success=0;for(let x=lo;x<=hi;x++){check(ref(x)===staged(x),"checked strength reduction");if(ref(x)===null)failures++;else success++;}
 const wrapping=x=>((x*8+128)&255)-128;
 check(failures===224&&success===32,"exhaustive partitions");
 check(ref(16)===null&&wrapping(16)===-128,"wrapping mutation");
 check(ref(-16)===-128&&ref(15)===120,"boundary");
})();
console.log("host model assertions passed");
