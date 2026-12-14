import {test} from 'node:test';
import assert from 'node:assert/strict';
import {compose} from './composed-execution-receipt-v1.mjs';
const expected={backend:'llvm',source:'1'.repeat(64),compiler:'2'.repeat(64),profile:'3'.repeat(64)};
const build={...expected,stage:'compile',scope:'actual',status:'pass',artifact:'4'.repeat(64)};
const run={...build,stage:'execute'};
test('exact trusted actual passes compose',()=>assert.equal(compose(expected,build,run,true,true),true));
test('every scope mismatch and invalid digest fails',()=>{
  for(const key of ['backend','source','compiler','profile','artifact']){
    for(const value of [undefined,null,'','0'.repeat(64),'F'.repeat(64),key==='backend'?'forge':'9'.repeat(64)]){
      assert.equal(compose(expected,{...build,[key]:value},run,true,true),false);
      assert.equal(compose(expected,build,{...run,[key]:value},true,true),false);
    }
  }
});
test('synthetic, nonpass, reversed and untrusted receipts fail',()=>{
  for(const status of ['fail','unknown','not-executed','reviewed',null]){
    assert.equal(compose(expected,{...build,status},run,true,true),false);
    assert.equal(compose(expected,build,{...run,status},true,true),false);
  }
  assert.equal(compose(expected,run,build,true,true),false);
  assert.equal(compose(expected,{...build,scope:'synthetic'},run,true,true),false);
  assert.equal(compose(expected,build,{...run,scope:'synthetic'},true,true),false);
  for(const v of [false,undefined,1,'true',{}]){
    assert.equal(compose(expected,build,run,v,true),false);
    assert.equal(compose(expected,build,run,true,v),false);
  }
});
test('implementation refinement against independent Boolean oracle',()=>{
  // 15 independent Boolean clauses of the SMT composition model.
  for(let n=0;n<32768;n++){
    const bit=i=>Boolean(n&(1<<i));
    const b={...build},r={...run};
    if(!bit(2))b.status='fail';if(!bit(3))r.status='fail';
    if(!bit(4))b.scope='synthetic';if(!bit(5))r.scope='synthetic';
    for(const [i,k] of ['source','compiler','backend','profile'].entries()){
      if(!bit(6+i*2))b[k]=k==='backend'?'forge':'9'.repeat(64);
      if(!bit(7+i*2))r[k]=k==='backend'?'forge':'8'.repeat(64);
    }
    if(!bit(14))r.artifact='9'.repeat(64);
    assert.equal(compose(expected,b,r,bit(0),bit(1)),n===32767,'mask '+n);
  }
  console.log('COMPOSED_RECEIPT_REFINEMENT_PASS masks=32768');
});

test('reject inherited receipt values and accessor properties without invoking getters',()=>{
  let calls=0;
  for(const key of ['backend','source','compiler','profile','stage','scope','status','artifact']){
    const r={...run};Object.defineProperty(r,key,{get(){calls++;return run[key];},enumerable:true});
    assert.equal(compose(expected,build,r,true,true),false);
    const inherited=Object.create(run);assert.equal(compose(expected,build,inherited,true,true),false);
  }
  assert.equal(calls,0);
  assert.equal(compose(Object.create(expected),build,run,true,true),false);
  assert.equal(compose(expected,[],run,true,true),false);
  assert.equal(compose(Object.assign(Object.create(null),expected),build,run,true,true),true);
});
