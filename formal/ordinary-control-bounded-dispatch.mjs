// Independent bounded reference oracle for ordinary CONTROL burst progress.
// Serialized FIFO only; urgent/append stutters are excluded from dispatch counts.
class Violation extends Error {}
function require(ok, tag, witness) {
  if (!ok) throw new Violation(tag + ': ' + JSON.stringify(witness));
}
function rank(k,p,b) { return (k+1)*(p+1)-b; }
function dispatch(k,p,b,urgent,ordinary,mode) {
  if (urgent) return ['urgent',p,mode==='urgent-reset'?0:b,false];
  if (ordinary && (b<k || (mode==='cap-inclusive' && b===k)))
    return ['ordinary',mode==='skip-prefix'?Math.max(0,p-1):p,
            mode==='no-burst-charge'?b:b+1,false];
  return ['data',Math.max(0,p-1),mode==='no-data-reset'?b:0,p===0];
}
function verify(mode='none') {
  let states=0, edges=0, witnesses=0;
  for(let k=1;k<=8;k++) {
    const memo=new Map();
    function lengths(p,b) {
      const key=p+':'+b;
      if(memo.has(key)) return memo.get(key);
      const out=new Set();
      for(const ordinary of [false,true]) {
        const [kind,np,nb,served]=dispatch(k,p,b,false,ordinary,mode);
        require(served || (np>=0 && nb>=0 && nb<=k && rank(k,np,nb)<rank(k,p,b)),
                'dispatch-rank',[k,p,b,kind,np,nb]);
        if(served) out.add(1);
        else for(const n of lengths(np,nb)) out.add(n+1);
      }
      memo.set(key,out);return out;
    }
    for(let p=0;p<=16;p++) for(let b=0;b<=k;b++) {
      states++;
      for(const urgent of [false,true]) for(const ordinary of [false,true]) {
        const [kind,np,nb,served]=dispatch(k,p,b,urgent,ordinary,mode);
        edges++;
        require(np>=0&&np<=p&&nb>=0&&nb<=k,'bounds',[k,p,b,kind,np,nb]);
        if(urgent) require(kind==='urgent'&&!served&&np===p&&nb===b,'urgent-stutter',[k,p,b]);
        else {
          require(kind===(ordinary&&b<k?'ordinary':'data'),'selection',[k,p,b,kind]);
          require(served || rank(k,np,nb)<rank(k,p,b),'progress',[k,p,b,kind]);
          if(kind==='ordinary') require(!served&&np===p&&nb===b+1,'ordinary-debt',[k,p,b,np,nb]);
          else require(nb===0&&np===Math.max(0,p-1)&&served===(p===0),'data-fifo',[k,p,b,np,nb]);
        }
      }
      const ap=mode==='append-increases-prefix'?p+1:p;
      require(rank(k,ap,b)===rank(k,p,b),'append-stutter',[k,p,b]);edges++;
      if(p>0) {
        const rp=mode==='remove-stutters'?p:p-1;
        require(rp===p-1&&rank(k,rp,b)<rank(k,p,b),'remove-progress',[k,p,b]);edges++;
      }
      const actual=lengths(p,b), lo=p+1, hi=rank(k,p,b);
      require(actual.size===hi-lo+1 && [...actual].every(n=>n>=lo&&n<=hi),
              'length-interval',[k,p,b,lo,hi,[...actual]]);
      witnesses+=actual.size;
    }
  }
  return {states,edges,witnesses};
}
function main(){
  const baseline=verify();
  const detected={};
  for(const mode of ['urgent-reset','cap-inclusive','skip-prefix','no-burst-charge','no-data-reset','append-increases-prefix','remove-stutters']){
    try {verify(mode);}
    catch(err){if(!(err instanceof Violation))throw err;detected[mode]=err.message;continue;}
    throw new Error('undetected '+mode);
  }
  console.log(JSON.stringify({baseline,detected}));
}
main();
