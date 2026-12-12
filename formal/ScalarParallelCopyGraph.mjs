// Independent reference for general scalar parallel-copy schedules.
// Each destination is unique, each operand is a source index or a constant.
// This is not production compiler code; the scheduler uses O(n) metadata.
import assert from 'node:assert/strict';
function schedule(initial, refs, mode="correct") {
  const n=refs.length, live=initial.slice(), pending=new Map();
  for(let i=0;i<n;i++) if(refs[i]!==i) pending.set(i,refs[i]);
  let temp, saves=0, moves=0, peak=0;
  while(pending.size) {
    const sources=new Set([...pending.values()].filter(x=>x>=0&&x<n));
    const d=[...pending.keys()].find(x=>!sources.has(x));
    if(d!==undefined) {
      const s=pending.get(d);
      live[d]=s===-1?temp:s===n?101:live[s];
      pending.delete(d); moves++;
      if(![...pending.values()].includes(-1)) temp=undefined;
    } else {
      assert.equal(temp,undefined,"temporary still in use");
      const d=pending.keys().next().value;
      temp=live[d]; saves++; peak=Math.max(peak,1);
      for(const [k,s] of pending) if(s===d) {
        pending.set(k,mode==="omit_save"?d:-1);
      }
    }
    if(moves+saves>2*n) throw Error("no progress");
  }
  return {live,moves,saves,peak};
}
let cases=0, cycles=0, multiple=0, fanout=0, maxSaves=0, maxPeak=0, mutantLost=0;
for(let n=0;n<=6;n++) {
  const limit=(n+1)**n;
  for(let x=0;x<limit;x++) {
    let q=x; const refs=[];
    for(let i=0;i<n;i++){refs.push(q%(n+1));q=Math.floor(q/(n+1));}
    const source=Array.from({length:n+2},(_,i)=>17*i-29);
    const expected=source.slice();
    for(let i=0;i<n;i++)expected[i]=refs[i]===n?101:source[refs[i]];
    const got=schedule(source,refs);
    assert.deepEqual(got.live,expected);
    assert.equal(got.moves,refs.filter((r,i)=>r!==i).length);
    assert.ok(got.peak<=1 && got.saves<=Math.floor(n/2));
    cases++; if(got.saves)cycles++; if(got.saves>1)multiple++;
    if(new Set(refs.filter(r=>r<n)).size<refs.filter(r=>r<n).length)fanout++;
    maxSaves=Math.max(maxSaves,got.saves);maxPeak=Math.max(maxPeak,got.peak);
    if(got.saves) {
      let rejected=false;
      try {rejected=JSON.stringify(schedule(source,refs,"omit_save").live)!==JSON.stringify(expected);}
      catch {rejected=true;}
      assert.ok(rejected);mutantLost++;
    }
  }
}
assert.ok(cases>100000&&cycles>0&&multiple>0&&fanout>0&&maxSaves===3&&maxPeak===1);
assert.equal(mutantLost,cycles);
console.log(JSON.stringify({cases,cycles,multiple,fanout,maxSaves,maxPeak,mutantLost}));
