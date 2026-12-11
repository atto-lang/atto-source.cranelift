import assert from 'node:assert/strict';
// Abstract fixed inventory of distinct accepted dispatches for one task.
// Operations are atomic, not a Java memory-model or progress proof.
// Q=queued, C=run claimed, L=live, D=discard claimed, X=released.
const ops = ['run','discard','enter','skip','yield','complete','discardFinish'];
const clone = s => ({...s, phase:[...s.phase], receipts:[...s.receipts], entries:[...s.entries]});
const same = (a,b) => JSON.stringify(a) === JSON.stringify(b);
function init(n) { return {phase:Array(n).fill('Q'), receipts:Array(n).fill(0), entries:Array(n).fill(0), debt:n, terminal:false, retired:0}; }
function step(s, op, i = -1, mutant = '') {
  const t=clone(s); const p=s.phase[i]; const live=s.phase.includes('L');
  const release=()=>{t.phase[i]='X'; t.receipts[i]++; t.debt--;};
  switch(op) {
    case 'run': if(p==='Q') t.phase[i]='C'; break;
    case 'discard':
      if(p==='Q') t.phase[i]='D';
      else if(mutant==='duplicate-discard' && p==='L') release();
      break;
    case 'enter':
      if(p==='C' && (!s.terminal || mutant==='terminal-entry') && (!live || mutant==='double-live')) {t.phase[i]='L'; t.entries[i]++;}
      break;
    case 'skip': if(p==='C' && (s.terminal || live)) release(); break;
    case 'yield': if(p==='L') release(); break;
    case 'complete': if(p==='L') {release(); t.terminal=true;} break;
    case 'discardFinish':
      if(p==='D') {release(); t.terminal=true;}
      else if(mutant==='double-receipt' && p==='X') release();
      break;
    case 'cancel': t.terminal=true; if(mutant==='cancel-debt') t.debt=0; break;
    case 'retire': if(s.terminal && (s.debt===0 || mutant==='early-retire') && !s.retired) t.retired++; break;
    default: throw Error(op);
  }
  return t;
}
function invariant(s,t,op,i) {
  const n=t.phase.length;
  assert.ok(t.debt>=0 && t.debt<=n);
  assert.equal(t.debt,t.phase.filter(p=>p!=='X').length);
  assert.equal(t.debt+t.receipts.reduce((a,b)=>a+b,0),n);
  assert.ok(t.phase.filter(p=>p==='L').length<=1);
  for(let j=0;j<n;j++) {
    assert.equal(t.receipts[j],Number(t.phase[j]==='X'));
    assert.ok(t.entries[j]===0 || t.entries[j]===1);
    if(t.phase[j]==='L') assert.equal(t.entries[j],1);
    if(t.phase[j]!=='L' && t.phase[j]!=='X') assert.equal(t.entries[j],0);
    assert.ok(t.receipts[j]>=s.receipts[j] && t.entries[j]>=s.entries[j]);
    if(j!==i) {assert.equal(t.phase[j],s.phase[j]); assert.equal(t.receipts[j],s.receipts[j]); assert.equal(t.entries[j],s.entries[j]);}
    if(s.terminal) assert.equal(t.entries[j],s.entries[j]);
  }
  assert.ok(!s.terminal || t.terminal);
  assert.ok(t.retired===0 || t.retired===1);
  assert.ok(t.retired>=s.retired);
  if(t.retired) assert.ok(t.terminal && t.debt===0 && !t.phase.includes('L'));
  if(op==='cancel') {assert.equal(t.debt,s.debt); assert.deepEqual(t.receipts,s.receipts);}
  if((op==='run'||op==='discard') && s.phase[i]!=='Q') assert.ok(same(s,t));
  if(s.phase.includes('L') && !(s.phase[i]==='L' && (op==='yield'||op==='complete'))) assert.equal(t.phase[s.phase.indexOf('L')],'L');
}
function check(n) {
  const start=init(n), queue=[start], seen=new Set([JSON.stringify(start)]);
  let edges=0, changed=0, retired=0;
  const witnesses={};
  for(let k=0;k<queue.length;k++) {
    const s=queue[k]; if(s.retired) retired++;
    for(const [op,i] of [...Array.from({length:n},(_,i)=>ops.map(op=>[op,i])).flat(),['cancel',-1],['retire',-1]]) {
      const t=step(s,op,i); invariant(s,t,op,i); edges++;
      if(!same(s,t)) changed++;
      const key=JSON.stringify(t); if(!seen.has(key)) {seen.add(key); queue.push(t);}
      for(const m of ['duplicate-discard','terminal-entry','double-live','double-receipt','cancel-debt','early-retire']) {
        if(witnesses[m]) continue;
        try { invariant(s,step(s,op,i,m),op,i); }
        catch(e) {if(!(e instanceof assert.AssertionError)) throw e; witnesses[m]={phase:s.phase,terminal:s.terminal,op,i};}
      }
    }
  }
  assert.equal(Object.keys(witnesses).length,6); assert.ok(retired>0);
  return {inventory:n,states:seen.size,edges,changed,retired,mutations:Object.keys(witnesses).sort(),witnesses};
}
console.log(JSON.stringify({scope:'BOUNDED_ABSTRACT_FIXED_INVENTORY_ONLY',results:[check(2),check(3)]}));
