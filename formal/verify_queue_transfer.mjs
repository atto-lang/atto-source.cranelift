// Atomic serialized queue transfer reference. Lane ID doubles as destination domain for this bounded pilot.
// Includes stale-domain initial states to test safe repair. No concurrent deque or memory-order proof.
function verify(){
 const states=[];for(const loc of [-1,0,1])for(let gen=0;gen<=2;gen++)for(const domain of [0,1])for(const phase of ["ready","running","terminal"])if((phase==="ready")||(loc===-1))states.push({loc,gen,domain,phase});
 function move(s,i,from,to,g,mut="none"){
  const a=s[i],used=s.filter(x=>x.loc===to).length;
  if(a.phase!=="ready"||a.loc!==from||from===to||g!==a.gen&&mut!=="stale"||a.domain!==to&&mut!=="domain"||used>=1&&mut!=="capacity")return s;
  return s.map((x,j)=>j===i?{...x,loc:to}:x);
 }
 let cases=0,checks=0;const mutants={stale:0,domain:0,capacity:0};const check=v=>{checks++;if(!v)throw Error("invariant")};
 for(const a of states)for(const b of states){
 const s=[a,b];if([0,1].some(l=>s.filter(x=>x.loc===l).length>1))continue;
 for(let i=0;i<2;i++)for(const from of [0,1])for(const to of [0,1])for(let g=0;g<=2;g++){
 const n=move(s,i,from,to,g);cases++;
 check(n.filter(x=>x.loc!==-1).length===s.filter(x=>x.loc!==-1).length);
 check([0,1].every(l=>n.filter(x=>x.loc===l).length<=1));
 check(n[1-i]===s[1-i]);
 check(n[i].gen===s[i].gen&&n[i].phase===s[i].phase&&n[i].domain===s[i].domain);
 check(n===s||n[i].loc===to&&s[i].loc===from&&s[i].domain===to&&s[i].phase==="ready"&&g===s[i].gen);
 check(g===s[i].gen||n===s);
 for(const m of Object.keys(mutants))if(JSON.stringify(move(s,i,from,to,g,m))!==JSON.stringify(n))mutants[m]++;
 }}
 if(Object.values(mutants).some(x=>x===0))throw Error("mutant survived");
 return {scope:"ATOMIC_TRANSFER_REFERENCE_ONLY",cases,checks,mutants};
}
console.log(JSON.stringify(verify()));
