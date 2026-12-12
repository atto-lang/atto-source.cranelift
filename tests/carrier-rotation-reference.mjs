// HOST_REFERENCE_ONLY: independent arithmetic check of advisory victim selection.
import assert from 'node:assert/strict';
const rotations=[-2147483648,-2147483647,-1,0,1,2147483646,2147483647];
let rotationsChecked=0,globalChecked=0,mutants=[0,0,0,0];
for(let m=1;m<=511;m++)for(const rotation of rotations){
  const shift=Number((BigInt(rotation)%BigInt(m)+BigInt(m))%BigInt(m));
  const thieves=[...new Set([0,Math.floor(m/2),m])];
  const visited=new Set(),global=thieves.map(()=>new Set());
  for(let rank=0;rank<m;rank++){
    const value=(rotation+rank)%m;
    const actual=value<0?value+m:value+0;
    const oracle=shift+rank<m?shift+rank:shift+rank-m;
    assert.equal(actual,oracle);assert(!visited.has(actual));visited.add(actual);rotationsChecked++;
    if(shift+rank!==oracle)mutants[0]++;
    if((shift+rank<=m?shift+rank:shift+rank-m)!==oracle)mutants[1]++;
    for(let i=0;i<thieves.length;i++){
      const thief=thieves[i],victim=actual>=thief?actual+1:actual;
      assert(victim>=0&&victim<=m&&victim!==thief&&!global[i].has(victim));global[i].add(victim);globalChecked++;
      if(actual===thief)mutants[2]++;
      if((actual>thief?actual+1:actual)===thief)mutants[3]++;
    }
  }
  assert.equal(visited.size,m);for(const seen of global)assert.equal(seen.size,m);
}
assert(mutants.every(n=>n>0));
console.log(JSON.stringify({scope:'HOST_REFERENCE_ONLY',rotationsChecked,globalChecked,mutants}));
