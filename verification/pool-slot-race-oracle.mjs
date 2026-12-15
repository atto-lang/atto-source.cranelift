import fs from 'node:fs';
import assert from 'node:assert/strict';
const perms=a=>a.length===0?[[]]:a.flatMap((x,i)=>perms(a.filter((_,j)=>i!==j)).map(p=>[x,...p]));
const orders=perms([0,1,2,3]);
// Row: start,end,result for release and two reserves; start,end,x,y for snapshot; final x,y.
function legal(v){
 if(v.length!==15||v.some(x=>!Number.isSafeInteger(x)||x<0))return false;
 const e=[[...v.slice(0,3)],[...v.slice(3,6)],[...v.slice(6,9)],[...v.slice(9,13)]],final=v.slice(13);
 const ticks=e.flatMap(x=>x.slice(0,2));
 if(new Set(ticks).size!==8||ticks.some(x=>x>7)||e.some(x=>x[0]>=x[1])||e.slice(0,3).some(x=>x[2]>1))return false;
 return orders.some(p=>{
  const pos=p.map((_,i)=>p.indexOf(i));
  if(e.some((a,i)=>e.some((b,j)=>a[1]<b[0]&&pos[i]>pos[j])))return false;
  let owner=0,x=1,y=1;
  for(const i of p){
   if(i===0){const ok=owner===0;if(e[i][2]!==Number(ok))return false;if(ok){owner=-1;x=y=0;}}
   else if(i<3){const ok=owner===-1;if(e[i][2]!==Number(ok))return false;if(ok){owner=i;x=i===1?2:0;y=i===2?2:0;}}
   else if(e[i][2]!==x||e[i][3]!==y)return false;
  }
  return final[0]===x&&final[1]===y;
 });
}
const good=[0,1,1,2,3,1,4,5,0,6,7,2,0,2,0];
assert(legal(good));
for(const [i,x] of [[2,0],[8,1],[11,1],[13,0],[3,0]]){const bad=good.slice();bad[i]=x;assert(!legal(bad));}
const rows=fs.readFileSync(0,'utf8').trim().split('\n');
assert.equal(rows.length,128);
for(const row of rows){assert(/^[0-9]+(?: [0-9]+){14}$/.test(row));assert(legal(row.split(' ').map(Number)),row);}
console.log('POOL_SLOT_RACE_PASS histories=128 oracle_controls=6');
