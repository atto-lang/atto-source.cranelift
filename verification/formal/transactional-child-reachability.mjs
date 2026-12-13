// Bounded reference: two parents, two non-reused children, atomic graph lock.
// Parent cancellation is fixed per profile; callbacks are counted, not executed.
// No allocator, C++ refinement, concurrent memory-model or liveness claim.
import assert from 'node:assert/strict';
const key=s=>JSON.stringify(s);
const has=(mask,i)=>(mask&(1<<i))!==0;
const clone=s=>JSON.parse(key(s));
function notify(t,p,mutant){
  if(t.wait[p] && (t.life[p]===0 || mutant==='early-notice')) {
    t.notice[p]++; if(mutant!=='repeat-notice')t.wait[p]=false;
  }
}
function step(s,op,i,p,fail,cancelled,mutant){
  const t=clone(s), bit=1<<i, old=s.parent[i];
  if(op==='seal'){
    if(s.sealed[p])return [false,s];
    t.sealed[p]=true;t.wait[p]=s.life[p]!==0;return [true,t];
  }
  if(op==='retire'){
    if(old<0)return [false,s];
    t.life[old]&=~bit;t.active[old]&=~bit;t.parent[i]=-1;t.kind[i]=3;
    notify(t,old,mutant);return [true,t];
  }
  const adopt=op==='adopt', inherited=!adopt&&cancelled[p];
  if((s.sealed[p]&&mutant!=='sealed-admit') || (adopt?(s.kind[i]!==1||old===p||cancelled[p]):s.kind[i]!==0))return [false,s];
  if(fail===3&&!inherited || fail===2&&inherited)return [false,s];
  if(adopt&&mutant==='detach-early'){t.life[old]&=~bit;t.active[old]&=~bit;}
  if(fail===3&&mutant!=='publish-before-reason')return [false,s];
  if(fail===1)return [false,mutant==='detach-early'?t:s];
  t.life[p]|=bit;
  if(fail===2){if(mutant==='lost-rollback'||mutant==='detach-early')return [false,t];return [false,s];}
  if(!inherited&&mutant!=='omit-active')t.active[p]|=bit;
  if(adopt){t.life[old]&=~bit;t.active[old]&=~bit;notify(t,old,mutant);}
  t.parent[i]=p;t.kind[i]=inherited?2:1;
  return [true,t];
}
function explore(cancelled,mutant='none'){
  const start={parent:[-1,-1],kind:[0,0],life:[0,0],active:[0,0],sealed:[false,false],wait:[false,false],notice:[0,0]};
  const queue=[start],seen=new Set([key(start)]),ops=[];
  for(let p=0;p<2;p++)ops.push(['seal',0,p,0]);
  for(let i=0;i<2;i++){
    ops.push(['retire',i,0,0]);
    for(let p=0;p<2;p++)for(const op of ['create','adopt'])for(let fail=0;fail<=3;fail++)ops.push([op,i,p,fail]);
  }
  const stats={states:0,transitions:0,creates:0,adoptions:0,failedPreparations:0,notices:0,inherited:0};
  for(let k=0;k<queue.length;k++)for(const [op,i,p,fail] of ops){
    const s=queue[k],old=s.parent[i],adopt=op==='adopt',inherited=!adopt&&cancelled[p];stats.transitions++;
    const [ok,t]=step(s,op,i,p,fail,cancelled,mutant);
    const eligible=op==='seal'?!s.sealed[p]:op==='retire'?old>=0:!s.sealed[p]&&(adopt?s.kind[i]===1&&old!==p&&!cancelled[p]:s.kind[i]===0);
    const applicable=fail===0||fail===1||fail===2&&!inherited||fail===3&&inherited;
    assert.equal(ok,eligible&&fail===0,'exact operation result');
    if(!ok){assert.equal(key(t),key(s),'failed transaction stutters');if(eligible&&applicable&&fail)stats.failedPreparations++;}
    for(let j=0;j<2;j++){
      assert.ok(t.parent[j]>=-1&&t.parent[j]<=1);
      assert.equal(t.parent[j]>=0,t.kind[j]===1||t.kind[j]===2,'lifetime identity');
      for(let a=0;a<2;a++){
        assert.equal(has(t.life[a],j),t.parent[j]===a,'lifetime membership');
        assert.equal(has(t.active[a],j),t.parent[j]===a&&t.kind[j]===1,'active membership');
      }
      assert.ok(!s.sealed[j]||t.sealed[j],'seal irreversible');
      const drained=ok&&(op==='retire'||adopt)&&old===j&&s.wait[j]&&t.life[j]===0;
      assert.equal(t.notice[j],s.notice[j]+Number(drained),'notice only on committed last-child removal');
      assert.ok(t.notice[j]<=1,'one-shot notification');
      if(t.wait[j])assert.ok(t.sealed[j]&&t.life[j]!==0,'observer debt retained only with live children');
      if(drained)stats.notices++;
    }
    if(ok&&op==='create'){stats.creates++;if(inherited)stats.inherited++;assert.equal(t.kind[i],inherited?2:1);}
    if(ok&&adopt){stats.adoptions++;assert.equal(t.parent[i],p);}
    const id=key(t);if(!seen.has(id)){seen.add(id);queue.push(t);}
  }
  stats.states=seen.size;return stats;
}
const total={states:0,transitions:0,creates:0,adoptions:0,failedPreparations:0,notices:0,inherited:0};
const profiles=[[false,false],[false,true],[true,false],[true,true]];
for(const profile of profiles){const r=explore(profile);for(const k of Object.keys(total))total[k]+=r[k];}
for(const k of Object.keys(total))assert.ok(total[k]>0,'nonvacuity '+k);
const mutants=['lost-rollback','detach-early','publish-before-reason','early-notice','repeat-notice','omit-active','sealed-admit'];
for(const mutant of mutants){let found=false;try{for(const p of profiles)explore(p,mutant);}catch(e){if(e.code!=='ERR_ASSERTION')throw e;found=true;console.log('MUTANT_DETECTED '+mutant);}assert.ok(found,'undetected '+mutant);}
console.log('OWNERSHIP_REACHABILITY_PASS '+JSON.stringify({...total,profiles:profiles.length,mutants:mutants.length}));
