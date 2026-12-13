// Finite split-phase reference: two lanes, binary scalar, retirement and detached receipts.
// Model assumptions: STOP denies new publication, admitted loans drain, detached receipts
// are canceled explicitly before reclaim. No Java memory-model or compiler refinement claim.
import assert from 'node:assert/strict';
const initial={life:'live',value:0,lanes:['idle','idle']};
const actions=[{kind:'stop'},{kind:'reclaim'}];
for(const lane of [0,1]) for(const kind of ['read','write','update','detach','release','publish','cancel']) actions.push({kind,lane});
const loan=x=>x==='read'||x==='write';
const detached=x=>x==='d0'||x==='d1';
const mutants=['overlapWriter','admitAfterStop','publishUnderLoan','wrongSnapshot','publishAfterStop','reclaimOutstanding','cancelLoan','lostUpdate','lostRelease'];
function step(s,a,m=''){
  const n={...s,lanes:[...s.lanes]};let output=null,accepted=false;
  const l=s.lanes[a.lane],live=s.life==='live';
  const permit=(ok,fn)=>{if(ok){accepted=true;fn();}};
  const set=x=>{n.lanes[a.lane]=x;};
  switch(a.kind){
    case 'stop': permit(live,()=>{n.life='retiring';});break;
    case 'reclaim': permit(s.life==='retiring'&&(m==='reclaimOutstanding'||s.lanes.every(x=>x==='idle')),()=>{n.life='reclaimed';});break;
    case 'read': permit((live||m==='admitAfterStop'&&s.life==='retiring')&&l==='idle'&&(m==='overlapWriter'||!s.lanes.includes('write')),()=>set('read'));break;
    case 'write': permit((live||m==='admitAfterStop'&&s.life==='retiring')&&l==='idle'&&(m==='overlapWriter'||!s.lanes.some(loan)),()=>set('write'));break;
    case 'update': permit(live&&l==='write',()=>{n.value=m==='lostUpdate'?s.value:1-s.value;});break;
    case 'detach': permit(live&&l==='read',()=>set('d'+(m==='wrongSnapshot'?1-s.value:s.value)));break;
    case 'release': permit(s.life!=='reclaimed'&&loan(l),()=>set(m==='lostRelease'?l:'idle'));break;
    case 'publish': permit((live||m==='publishAfterStop'&&s.life==='retiring')&&(detached(l)||m==='publishUnderLoan'&&l==='read'),()=>{output=detached(l)?Number(l[1]):s.value;set('idle');});break;
    case 'cancel': permit(s.life!=='reclaimed'&&(detached(l)||m==='cancelLoan'&&loan(l)),()=>set('idle'));break;
  }
  return {n,output,accepted};
}
// Independent admission predicates and transition postconditions.
function verify(s,a,{n,output,accepted}){
  const l=s.lanes[a.lane],r=s.lanes.filter(x=>x==='read').length,w=s.lanes.filter(x=>x==='write').length;
  const live=s.life==='live',draining=s.life!=='reclaimed';
  const allows={stop:live,reclaim:s.life==='retiring'&&s.lanes.every(x=>x==='idle'),read:live&&l==='idle'&&w===0,write:live&&l==='idle'&&r+w===0,update:live&&l==='write',detach:live&&l==='read',release:draining&&loan(l),publish:live&&detached(l),cancel:draining&&detached(l)};
  if(accepted!==allows[a.kind])return 'admission';
  if(n.lanes.includes('write')&&n.lanes.filter(loan).length!==1)return 'writer exclusivity';
  if(n.life==='reclaimed'&&n.lanes.some(x=>x!=='idle'))return 'reclaim before drain';
  if(!accepted&&(JSON.stringify(n)!==JSON.stringify(s)||output!==null))return 'denial not atomic';
  if(accepted){
    const life=a.kind==='stop'?'retiring':a.kind==='reclaim'?'reclaimed':s.life;
    if(n.life!==life||n.value!==(a.kind==='update'?1-s.value:s.value))return 'life or scalar transition';
    if(a.lane!==undefined){
      const phase={read:'read',write:'write',update:l,detach:'d'+s.value,release:'idle',publish:'idle',cancel:'idle'};
      if(n.lanes[a.lane]!==phase[a.kind])return 'lane transition';
    }
  }
  if(a.lane!==undefined&&n.lanes[1-a.lane]!==s.lanes[1-a.lane])return 'foreign lane mutation';
  if(n.value!==s.value&&!(accepted&&a.kind==='update'))return 'unattributed state change';
  if(accepted&&a.kind==='detach'&&n.lanes[a.lane]!=='d'+s.value)return 'wrong detached value';
  if(accepted&&a.kind==='publish'&&(output!==Number(l[1])||n.lanes[a.lane]!=='idle'))return 'wrong output';
  if(!(accepted&&a.kind==='publish')&&output!==null)return 'unattributed publication';
  if(s.life!=='live'&&n.life==='live')return 'retirement monotonicity';
  return '';
}
const q=[initial],seen=new Set([JSON.stringify(initial)]),kills=Object.fromEntries(mutants.map(x=>[x,0]));
const covers={twoReaders:false,writer:false,detached:false,retiringLoan:false,retiringReceipt:false,reclaimed:false};
let transitions=0;
for(let i=0;i<q.length;i++)for(const a of actions){
  const s=q[i],out=step(s,a),n=out.n;assert.equal(verify(s,a,out),'');transitions++;
  for(const m of mutants)if(verify(s,a,step(s,a,m)))kills[m]++;
  covers.twoReaders||=n.lanes.every(x=>x==='read');covers.writer||=n.lanes.includes('write');covers.detached||=n.lanes.some(detached);
  covers.retiringLoan||=n.life==='retiring'&&n.lanes.some(loan);covers.retiringReceipt||=n.life==='retiring'&&n.lanes.some(detached);covers.reclaimed||=n.life==='reclaimed';
  const key=JSON.stringify(n);if(!seen.has(key)){seen.add(key);q.push(n);}
}
assert.ok(Object.values(covers).every(Boolean)&&Object.values(kills).every(n=>n>0));
console.log(JSON.stringify({states:seen.size,transitions,covers,mutants:kills,scope:'complete finite split-phase reference, not production refinement'}));
