// Exhaustive finite reference for versioned continuation admission, not runtime code.
// Two non-reused slots; coherent snapshots; atomic transitions; no memory-model claim.
import assert from 'node:assert/strict';
const busy = s => s.p.filter(p => p===1 || p===2).length;
const key = s => JSON.stringify(s);
function next(s, op, i, cap, limit, mutant) {
  const t = {p:[...s.p],v:s.v,closed:s.closed,q:[...s.q]};
  const bump = () => {t.v = s.v<limit ? s.v+1 : mutant==='wrap' ? 0 : limit;};
  const eligible = !s.closed && (s.v<limit || mutant==='admit-exhausted') && s.p[i]===0 && busy(s)<cap;
  if(op==='snapshot') {t.q[i]=eligible?s.v:-1;return [true,t];}
  if(op==='commit') {
    if(s.q[i]<0 || (s.q[i]!==s.v && mutant!=='stale') || s.p[i]!==0 || (s.v===limit && mutant!=='admit-exhausted')) return [false,s];
    t.p[i]=1;t.q[i]=-1;bump();return [true,t];
  }
  if(op==='retire' && s.p[i]===1) {
    if(mutant==='block-drain' && s.v===limit) return [false,s];
    t.p[i]=mutant==='early-refund'?3:2;bump();return [true,t];
  }
  if(op==='settle' && s.p[i]===2) {t.p[i]=3;bump();return [true,t];}
  if(op==='close' && (!s.closed || mutant==='reopen')) {t.closed=mutant==='reopen'?!s.closed:true;bump();return [true,t];}
  return [false,s];
}
function check(cap,limit,mutant='none') {
  const start={p:[0,0],v:0,closed:false,q:[-1,-1]};
  const queue=[start], seen=new Set([key(start)]);
  const ops=[['close',0],...['snapshot','commit','retire','settle'].flatMap(op=>[[op,0],[op,1]])];
  const stats={states:0,transitions:0,commits:0,staleDenials:0,exhaustedDenials:0,terminalAtLimit:0,closeAtLimit:0};
  for(let j=0;j<queue.length;j++) {
    const s=queue[j];
    for(const [op,i] of ops) {
      stats.transitions++;
      const [ok,t]=next(s,op,i,cap,limit,mutant);
      assert.ok(t.v>=s.v && t.v<=limit,'version monotonic and bounded');
      assert.ok(!s.closed || t.closed,'closure irreversible');
      assert.ok(busy(t)<=cap,'capacity conserved');
      if(!ok) assert.equal(key(t),key(s),'denial stutters');
      if(op==='snapshot') {
        assert.deepEqual(t.p,s.p,'snapshot preserves slots');assert.equal(t.v,s.v,'snapshot preserves version');assert.equal(t.closed,s.closed,'snapshot preserves closure');
      } else {
        const expected=op==='commit'?s.q[i]>=0 && s.q[i]===s.v && !s.closed && s.v<limit && s.p[i]===0 && busy(s)<cap:op==='retire'?s.p[i]===1:op==='settle'?s.p[i]===2:!s.closed;
        assert.equal(ok,expected,'atomic admission or terminal guard');
        if(ok) {
          assert.equal(t.v,Math.min(limit,s.v+1),'exact saturating increment');
          if(op==='commit') {assert.equal(t.p[i],1);assert.equal(busy(t),busy(s)+1);stats.commits++;}
          if(op==='retire') {assert.equal(t.p[i],2,'retirement retains receipt');assert.equal(busy(t),busy(s));}
          if(op==='settle') {assert.equal(t.p[i],3);assert.equal(busy(t),busy(s)-1);}
          if(op==='close') {assert.ok(t.closed);assert.deepEqual(t.p,s.p);if(s.v===limit)stats.closeAtLimit++;}
          else assert.equal(t.p[1-i],s.p[1-i],'sibling unchanged');
          if((op==='retire'||op==='settle') && s.v===limit)stats.terminalAtLimit++;
        }
        if(op==='commit' && !ok && s.q[i]>=0 && s.q[i]!==s.v)stats.staleDenials++;
        if(op==='commit' && !ok && s.v===limit)stats.exhaustedDenials++;
      }
      const k=key(t);if(!seen.has(k)){seen.add(k);queue.push(t);}
    }
  }
  stats.states=seen.size;return stats;
}
const total={states:0,transitions:0,commits:0,staleDenials:0,exhaustedDenials:0,terminalAtLimit:0,closeAtLimit:0};
for(let cap=0;cap<=2;cap++)for(let limit=1;limit<=5;limit++){const r=check(cap,limit);for(const k of Object.keys(total))total[k]+=r[k];}
for(const k of Object.keys(total))assert.ok(total[k]>0,'nonvacuity '+k);
const mutants=['stale','wrap','admit-exhausted','block-drain','early-refund','reopen'];
for(const mutant of mutants){let detected=false;try{for(let cap=1;cap<=2;cap++)for(let limit=1;limit<=5;limit++)check(cap,limit,mutant);}catch(e){if(e.code!=='ERR_ASSERTION')throw e;detected=true;console.log('MUTANT_DETECTED '+mutant);}assert.ok(detected,'undetected '+mutant);}
console.log('SNAPSHOT_REACHABILITY_PASS '+JSON.stringify({...total,profiles:15,mutants:mutants.length}));
