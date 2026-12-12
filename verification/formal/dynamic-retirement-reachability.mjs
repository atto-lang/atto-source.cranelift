// Bounded flat task graph: one parent, two non-reused children, debt <= 2.
// Atomic graph transitions. Delivery/cleanup completion events are abstract;
// this is not a proof of runtime refinement, callback execution or liveness.
import assert from 'node:assert/strict';
const key=s=>JSON.stringify(s), copy=s=>JSON.parse(key(s));
const terminal=c=>c.phase===2&&c.clean&&(!c.cancel||c.delivered)&&c.debt===0;
function step(s,op,i,mutant){
  const t=copy(s), c=t.children[i];
  if(op==='seal'){
    if(s.sealed)return s;
    t.sealed=true;t.wait=t.children.some(x=>x.phase===1||x.phase===2);
  }else if(op==='cancel-parent'){
    if(s.cancel)return s;
    t.cancel=true;
    for(const x of t.children)if(x.phase===1&&!x.cancel&&mutant!=='lost-cancel'){x.cancel=true;x.delivered=false;}
  }else if(op==='spawn'){
    if(c.phase!==0||(s.sealed&&mutant!=='sealed-spawn'))return s;
    c.phase=1;c.cancel=s.cancel;c.delivered=s.cancel;
  }else if(op==='cancel-child'){
    if(c.phase!==1||c.cancel)return s;
    c.cancel=true;c.delivered=false;
  }else if(op==='deliver'){
    if(!c.cancel||c.delivered||c.phase===3)return s;
    c.delivered=true;
  }else if(op==='register'){
    if(c.phase!==1||!c.cancel||c.debt===2)return s;
    c.debt++;
  }else if(op==='finish'){
    if(!c.debt)return s;
    c.debt--;
  }else if(op==='retire'){
    if(c.phase!==1)return s;
    c.phase=2;
  }else if(op==='cleanup'){
    if(c.phase!==2||c.clean)return s;
    c.clean=true;
  }else throw Error(op);
  for(const x of t.children){
    if(x.phase===2&&(x.clean||mutant==='skip-cleanup')&&(!x.cancel||x.delivered||mutant==='skip-batch')&&(x.debt===0||mutant==='skip-debt'))x.phase=3;
  }
  if(t.wait&&(t.children.every(x=>x.phase!==1&&x.phase!==2)||mutant==='early-notice')){t.notices++;if(mutant!=='repeat-notice')t.wait=false;}
  return t;
}
function explore(mutant='none'){
  const start={cancel:false,sealed:false,wait:false,notices:0,children:Array.from({length:2},()=>({phase:0,cancel:false,delivered:false,clean:false,debt:0}))};
  const queue=[start],seen=new Set([key(start)]),ops=[['seal',0],['cancel-parent',0]];
  for(let i=0;i<2;i++)for(const op of ['spawn','cancel-child','deliver','register','finish','retire','cleanup'])ops.push([op,i]);
  const counts={states:0,transitions:0,blockedBatch:0,blockedDebt:0,blockedCleanup:0,notices:0,inherited:0};
  for(let j=0;j<queue.length;j++)for(const [op,i] of ops){
    const s=queue[j],c=s.children[i],t=step(s,op,i,mutant);counts.transitions++;
    assert.ok(!s.sealed||t.sealed,'seal irreversible');assert.ok(!s.cancel||t.cancel,'cancellation irreversible');
    if(op==='cancel-parent'&&!s.cancel){assert.ok(t.cancel,'parent cancellation commits');for(let k=0;k<2;k++)if(s.children[k].phase===1)assert.ok(t.children[k].cancel,'active child cancellation propagated');}
    if(s.sealed&&op==='spawn')assert.equal(key(t),key(s),'sealed admission denied');
    for(let k=0;k<2;k++){
      const a=s.children[k],b=t.children[k];
      assert.ok(a.phase<=b.phase,'phase monotonic');assert.ok(!a.cancel||b.cancel,'child cancellation irreversible');
      assert.ok(b.debt>=0&&b.debt<=2,'debt bound');
      if(a.phase===2&&op==='register')assert.equal(a.debt,b.debt,'retirement fences debt admission');
      if(b.phase===3){assert.ok(b.clean,'cleanup before detach');assert.ok(!b.cancel||b.delivered,'batch before detach');assert.equal(b.debt,0,'debt before detach');}
      assert.ok(!terminal(b),'eligible detach must be committed');
      if(b.phase===2&&!b.clean)counts.blockedCleanup++;
      if(b.phase===2&&b.clean&&b.cancel&&!b.delivered)counts.blockedBatch++;
      if(b.phase===2&&b.clean&&b.debt>0)counts.blockedDebt++;
      if(op==='spawn'&&k===i&&a.phase===0&&b.phase===1&&s.cancel){assert.ok(b.cancel&&b.delivered,'inherited cancelled child');counts.inherited++;}
    }
    const drained=t.children.every(x=>x.phase!==1&&x.phase!==2);
    assert.equal(t.notices,s.notices+Number(s.wait&&drained),'notification only after last lifetime detach');
    assert.ok(t.notices<=1,'one shot');if(t.wait)assert.ok(!drained,'pending observer requires live membership');
    if(t.notices>s.notices)counts.notices++;
    const id=key(t);if(!seen.has(id)){seen.add(id);queue.push(t);}
  }
  counts.states=seen.size;return counts;
}
const result=explore();for(const [k,v] of Object.entries(result))assert.ok(v>0,'nonvacuity '+k);
const mutants=['sealed-spawn','skip-cleanup','skip-batch','skip-debt','early-notice','repeat-notice','lost-cancel'];
for(const m of mutants){let detected=false;try{explore(m);}catch(e){if(e.code!=='ERR_ASSERTION')throw e;detected=true;console.log('MUTANT_DETECTED '+m);}assert.ok(detected,'undetected '+m);}
console.log('DYNAMIC_RETIREMENT_PASS '+JSON.stringify({...result,mutants:mutants.length}));
