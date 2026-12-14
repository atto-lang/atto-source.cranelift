// Bounded scalar Array guest contract; no production allocator claims.
import assert from 'node:assert/strict';
export const budgets=[-1,8,23,24,55,56,119,120,247,248,249];
export const indices=[-(1n<<63n),-1n,0n,1n,1n<<32n,(1n<<63n)-1n];
export function histories(){
 const result=[];
 for(let h=0;h<16;h++){
  const ops=[];
  const count=[0,1,2,4,8,16,17,9][h%8];
  for(let i=0;i<count;i++){
   ops.push(['add',i===0?indices[0]:i===1?indices[5]:BigInt(h*100+i)]);
   if(i===0||i===3||i===7||i===15)ops.push(['size']);
   if(i===2||i===5){ops.push(['set',0n,-42n],['get',0n]);}
  }
  ops.push(['size'],['get',null],['set',null,BigInt(h)],['get',null]);
  assert.ok(ops.length<=32);
  result.push({selected:indices[h%indices.length],ops});
 }
 return result;
}
export function source({selected,ops}){
 const idx=x=>x===null?'chosen':String(x);
 const code=ops.map(([k,a,b])=>k==='add'?'v.add('+a+');':k==='size'?'stdio.println(v.size);':k==='get'?'stdio.println(v.get('+idx(a)+'));':'v.set('+idx(a)+','+b+');').join(' ');
 return 'fnc index():int{return '+selected+';} pub fnc main():void{let mut Array<int> v = new Array<int>(); val int chosen=index(); '+code+' return;}';
}
export function oracle(ops,index,budget){
 const values=[];let cap=1,charge=8,stdout='';
 if(budget<8||budget>248)return {status:12,stdout};
 for(const [k,a,b] of ops){
  if(k==='add'){
   if(values.length===cap){if(cap===16||charge+16*cap>budget)return {status:12,stdout};charge+=16*cap;cap*=2;}
   values.push(a);
  }else if(k==='size')stdout+=values.length+'\n';
  else {
   const i=a===null?index:a;
   if(i<0n||i>=BigInt(values.length))return {status:10,stdout};
   if(k==='set')values[Number(i)]=b;else if(k==='get')stdout+=values[Number(i)]+'\n';else throw Error('unknown operation');
  }
 }
 return {status:0,stdout};
}
export function selfTest(){
 const h=histories();assert.equal(new Set(h.map(source)).size,16);
 const cases=Object.create(null);let total=0;
 for(const {ops} of h)for(const b of budgets)for(const i of indices){
  const r=oracle(ops,i,b);cases[r.status]=(cases[r.status]||0)+1;total++;
 }
 assert.equal(total,1056);for(const k of [0,10,12])assert.ok(cases[k]>0);
 assert.deepEqual(oracle([['add',1n],['add',2n]],0n,23),{status:12,stdout:''});
 assert.deepEqual(oracle([['add',1n],['add',2n],['get',1n]],0n,24),{status:0,stdout:'2\n'});
 assert.deepEqual(oracle([['add',1n],['get',1n<<32n]],0n,248),{status:10,stdout:''});
 assert.equal(oracle(Array.from({length:17},()=>['add',1n]),0n,248).status,12);
 return {total,cases};
}
