// Independent finite oracle for the atomic aggregate STOP model.
// Counts transitions, not time; no implementation-refinement claim.
function verifyStopReturnSpectrum(mutation = "none", maxA=6, maxQ=3, maxC=3) {
  let profiles=0,states=0,pending=0,edges=0,triples=0;
  const require=(cond,msg)=>{if(!cond)throw new Error(msg)};
  for(let A=0;A<=maxA;A++)for(let Q=1;Q<=maxQ;Q++)for(let C=1;C<=maxC;C++){
    profiles++;
    const memo=new Map();
    const valid=([q,r,d,o,w,p,u])=>Math.min(q,r,d,o,w,p,u)>=0&&q<=Q&&q+r+d+o<=A&&w<=C&&r+p<=w&&u<=1&&(u===1||(q===0&&d===0));
    const rank=([q,r,d,o,w,p,u])=>2*q+r+d+o+w+p+u;
    function solve(s){
      const key=s.join(",");
      if(memo.has(key))return memo.get(key);
      const [q,r,d,o,w,p,u]=s,R=rank(s);
      require(valid(s),"invalid state "+key);
      states++;if(u)pending++;
      const next=[];
      if(q&&p&&mutation!=="omit-claim")next.push(["claim",[q-1,r+1,d,o,w,p-1,u]]);
      if(q&&u)next.push(["own-remove",[q-1,r,d+1,o,w,p,u]]);
      if(q)next.push(["other-remove",[q-1,r,d,o+1,w,p,u]]);
      if(d)next.push(["own-settle",[q,r,d-1,o,w,p,u]]);
      if(o&&mutation!=="omit-other-settle")next.push(["other-settle",[q,r,d,o-1,w,p,u]]);
      if(r)next.push(["finish",[q,r-1,d,o,w,p,u]]);
      if(p)next.push(["abandon",[q,r,d,o,w,p-1,u]]);
      if(w>r+p)next.push(["exit",[q,r,d,o,w-1,p,u]]);
      if(u&&q===0&&(d===0||mutation==="premature-return"))next.push(["return",[q,r,d,o,w,p,0]]);
      const results=new Set();
      if(!next.length){require(R===0,"nonterminal deadlock "+key);results.add("0,0,0");}
      for(const [kind,t] of next){
        edges++;require(valid(t)&&rank(t)<R,"invalid transition "+kind+" "+key);
        for(const item of solve(t)){
          const [a,b,k]=item.split(",").map(Number);
          results.add([a+u,b+1-u,k+Number(kind==="claim")].join(","));
        }
      }
      const expected=new Set();
      if(u){
        for(let k=0;k<=Math.min(q,p);k++)for(let before=q+d+1;before<=R-k;before++)expected.add([before,R-k-before,k].join(","));
      }else expected.add([0,R,0].join(","));
      require(results.size===expected.size&&[...expected].every(x=>results.has(x)),"spectrum mismatch "+key);
      triples+=results.size;memo.set(key,results);return results;
    }
    for(let q=0;q<=Math.min(A,Q);q++)for(let r=0;r<=A-q;r++)for(let d=0;d<=A-q-r;d++)for(let o=0;o<=A-q-r-d;o++)for(let w=r;w<=C;w++)for(let p=0;p<=w-r;p++)for(let u=0;u<=1;u++){
      const s=[q,r,d,o,w,p,u];if(valid(s))solve(s);
    }
  }
  return {profiles,states,pending,edges,triples};
}
const result = verifyStopReturnSpectrum();
const expected = {"profiles":63,"states":16211,"pending":13775,"edges":58454,"triples":105020};
if (JSON.stringify(result) !== JSON.stringify(expected)) throw new Error('enumeration census changed');
for (const m of ["omit-claim","omit-other-settle","premature-return"]) {
  let detected = false;
  try { verifyStopReturnSpectrum(m, 3, 2, 2); } catch (error) { detected = /spectrum mismatch|nonterminal deadlock|invalid transition/.test(String(error)); if (!detected) throw error; }
  if (!detected) throw new Error('mutant survived: '+m);
  console.log('STOP_RETURN_MUTANT_DETECTED', m);
}
console.log('STOP_RETURN_SPECTRUM_PASS', JSON.stringify(result));
