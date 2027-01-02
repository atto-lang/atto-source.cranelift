// Portable self-checking guest generator; all guard code comes from the pinned fixture.
export function boundaryGuests(source) {
  const marker="pub fnc claim_cases(): int {";
  if(source.split(marker).length!==2)throw Error("canonical fixture prefix absent");
  const oldHelper="pub fnc mismatch(int actual, int expected): int {\n  return (actual - expected) * (actual - expected);\n}\n";
  const newHelper="pub fnc mismatch(int actual, int expected): int {\n  if actual eq expected { return 0; }\n  return 1;\n}\n";
  const original=source.split(marker)[0];
  if(original.split(oldHelper).length!==2||!original.endsWith(oldHelper))throw Error("canonical mismatch helper drift");
  const prefix=original.replace(oldHelper,newHelper);
  const domain=[-(1n<<63n),-1n,0n,1n,2n,3n,(1n<<63n)-1n];
  const literal=x=>x<0n?x===domain[0]?"((0 - 9223372036854775807) - 1)":`(0 - ${-x})`:String(x);
  const clock=(now,watermark)=>now>=0n&&now>=watermark;
  const complete=(s,n,w,d,t,e)=>s===0n&&clock(n,w)&&n<d&&t>0n&&t===e;
  const specs=[
    ["clock_ok",[2n,1n],clock],
    ["claim_allowed",[0n,2n,1n,2n,1n],(s,n,w,d,t)=>s===0n&&clock(n,w)&&d<=n&&t>0n],
    ["complete_allowed",[0n,2n,1n,3n,1n,1n],complete],
    ["renew_allowed",[0n,2n,1n,3n,1n,1n,4n],(s,n,w,d,t,e,p)=>complete(s,n,w,d,t,e)&&p>d]
  ];
  const guests=[];
  let admitted=0;
  for(const [name,anchor,oracle] of specs){
    for(let i=0;i<anchor.length;i++){
      const cases=domain.map(v=>{const a=anchor.slice();a[i]=v;const expected=oracle(...a)?1:0;admitted+=expected;return {a,expected}});
      function guest(mutant){
        const terms=cases.map(({a,expected},j)=>`mismatch(${name}(${a.map(literal).join(", ")}), ${mutant&&j===0?1-expected:expected})`);
        return prefix+`pub fnc main(): int {\n  if (${terms.join(" +\n    ")}) eq 0 { return 42; }\n  return 1;\n}\n`;
      }
      guests.push({name:`${name}-${i}`,source:guest(false),expected:42n,cases:7});
      if(i===0)guests.push({name:`${name}-${i}-wrong-oracle`,source:guest(true),expected:1n,cases:7});
    }
  }
  return {guests,admitted,baselineCases:140,baselineGuests:20,controls:4};
}
