// Independent finite-state reference, not a native runtime implementation.
// Explore every reachable state for capacities 0..3 and issuance ceilings 1..4.
// Atomic transitions and one persistent issuance domain; no scheduling/fairness claim.
import assert from 'node:assert/strict';

function step(s, op, index, presented, limit, mutant) {
  const current = s.slots[index];
  const valid = index >= 0 && index < s.slots.length;
  let admit = op === 'admit' && valid && current[0] === 0 &&
    (!s.closed || mutant === 'admit-closed') && (s.issued < limit || mutant === 'wrap');
  let capture = op === 'capture' && valid && current[0] === 1 &&
    (presented === current[1] || mutant === 'stale-capture');
  let release = op === 'release' && valid &&
    (current[0] === 2 || mutant === 'duplicate-release') &&
    (presented === current[1] || mutant === 'stale-release');
  let close = op === 'close' && (!s.closed || mutant === 'reopen');
  if (!(admit || capture || release || close)) return [false, s];
  const t = { issued:s.issued, closed:s.closed, retired:s.retired.slice(), slots:s.slots.map(v=>v.slice()) };
  if (admit) {
    t.issued = s.issued === limit ? 1 : s.issued + 1;
    t.slots[index] = [1, mutant === 'reuse-ticket' ? Math.max(1,s.issued) : t.issued];
  } else if (capture) {
    t.slots[index] = [2,current[1]];
  } else if (release) {
    t.slots[index] = [0,0];
    if (mutant !== 'lose-retirement') t.retired.push(current[1]);
    t.retired.sort((a,b)=>a-b);
  } else if (close) {
    t.closed = mutant === 'reopen' ? !s.closed : true;
  }
  return [true,t];
}

const key = s => JSON.stringify(s);
const rank = s => s.slots.reduce((sum,[phase])=>sum+(phase===1?2:phase===2?1:0),0);
function invariant(s, limit) {
  assert.ok(Number.isSafeInteger(s.issued) && s.issued >= 0 && s.issued <= limit,'issuance bound');
  const live=[];
  for(const [phase,ticket] of s.slots) {
    assert.ok([0,1,2].includes(phase),'phase');
    if(phase===0) assert.equal(ticket,0,'empty ticket');
    else { assert.ok(ticket>0 && ticket<=s.issued,'live ticket bound'); live.push(ticket); }
  }
  const partition=[...live,...s.retired].sort((a,b)=>a-b);
  assert.deepEqual(partition,Array.from({length:s.issued},(_,i)=>i+1),'issued identities partition into distinct live and retired tickets');
  assert.equal(rank(s)===0,live.length===0,'rank zero iff empty');
}

function explore(n,limit,mutant='none') {
  const initial={issued:0,closed:false,retired:[],slots:Array.from({length:n},()=>[0,0])};
  const queue=[initial],seen=new Set([key(initial)]);
  let transitions=0,admitted=0,retiredDenials=0,reuses=0,closedDrains=0,exhaustions=0;
  const ops=[['close',-1,0]];
  for(let i=-1;i<=n;i++) {
    ops.push(['admit',i,0]);
    for(let p=-1;p<=limit+1;p++) {ops.push(['capture',i,p],['release',i,p]);}
  }
  for(let cursor=0;cursor<queue.length;cursor++) {
    const s=queue[cursor]; invariant(s,limit);
    for(const [op,i,p] of ops) {
      transitions++;
      const [ok,t]=step(s,op,i,p,limit,mutant);
      invariant(t,limit);
      assert.ok(!s.closed || t.closed,'irreversible closure');
      assert.ok(t.issued>=s.issued,'issuance monotonic');
      if(!ok) assert.equal(key(t),key(s),'denial stutters');
      else {
        admitted++;
        assert.ok(!s.closed || op!=='admit','closed admission');
        if(op==='admit') {
          assert.equal(t.issued,s.issued+1,'admission advances issuance exactly once');
          assert.deepEqual(t.slots[i],[1,t.issued],'fresh identity');
          if(s.retired.length) reuses++;
        } else assert.equal(t.issued,s.issued,'nonadmission preserves issuance');
        if(op==='capture'||op==='release') {
          assert.equal(s.slots[i][0],op==='capture'?1:2,'authenticated phase');
          assert.equal(s.slots[i][1],p,'authenticated identity');
          assert.ok(!s.retired.includes(p),'retired identity never authenticates');
          if(s.closed) {assert.ok(rank(t)<rank(s),'closed active step decreases rank');closedDrains++;}
        }
        if(op==='close') assert.deepEqual(t.slots,s.slots,'close preserves resource map');
      }
      if(!ok && (op==='capture'||op==='release') && s.retired.includes(p)) retiredDenials++;
      if(!ok && op==='admit' && !s.closed && s.issued===limit && s.slots[i]?.[0]===0) exhaustions++;
      if(s.closed) for(const old of s.retired) assert.ok(t.retired.includes(old),'retirement is persistent');
      const k=key(t);if(!seen.has(k)){seen.add(k);queue.push(t);}
    }
  }
  if(n>0) {assert.ok(retiredDenials>0 && closedDrains>0 && exhaustions>0,'reachable controls');if(limit>1)assert.ok(reuses>0,'reachable reuse');}
  return {states:seen.size,transitions,admitted,retiredDenials,reuses,closedDrains,exhaustions};
}
const totals={states:0,transitions:0,admitted:0,retiredDenials:0,reuses:0,closedDrains:0,exhaustions:0};
for(let n=0;n<=3;n++)for(let limit=1;limit<=4;limit++){
  const result=explore(n,limit);
  for(const k of Object.keys(totals))totals[k]+=result[k];
}
const mutants=['admit-closed','wrap','stale-capture','stale-release','duplicate-release','reopen','reuse-ticket','lose-retirement'];
for(const mutant of mutants) {
  let detected=false;
  try {explore(2,3,mutant);} catch(e) {if(e.code!=='ERR_ASSERTION')throw e;detected=true;console.log('MUTANT_DETECTED',mutant,e.message.split('\n')[0]);}
  assert.ok(detected,'undetected mutant: '+mutant);
}
console.log('TICKET_REACHABILITY_PASS',JSON.stringify({...totals,profiles:16,mutants:mutants.length}));
