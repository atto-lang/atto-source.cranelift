import assert from 'node:assert/strict';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
import {selectorCases} from './fixtures/conditional-return-selector-corpus.mjs';
assert.equal(process.argv.length,3);
const compiler=resolve(process.argv[2]);
const cases=selectorCases();
assert.equal(cases.length,318);
assert.equal(new Set(cases.map(c=>c.id)).size,318);
const dir=mkdtempSync(join(tmpdir(),'cranelift-selector-'));
const source=join(dir,'guest.atto'),object=join(dir,'guest.o'),driver=join(dir,'driver.c'),exe=join(dir,'guest');
function invoke(cmd,args){const r=spawnSync(cmd,args,{cwd:dir,timeout:30000,maxBuffer:8*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;}
function run(cmd,args){const r=invoke(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;}
function execute(c,expected,status){
  writeFileSync(source,c.source);
  const emitted=invoke(compiler,['emit-object',source]);
  assert.equal(emitted.status,0,emitted.stderr.toString());
  assert.equal(emitted.stderr.length,0,c.id);
  assert.ok(emitted.stdout.length,c.id);
  const repeat=invoke(compiler,['emit-object',source]);
  assert.equal(repeat.status,0,repeat.stderr.toString());
  assert.deepEqual(repeat.stdout,emitted.stdout,c.id+' deterministic object');
  writeFileSync(object,emitted.stdout);
  const value=BigInt(expected);
  const literal=value===-(1n<<63n)?'INT64_MIN':'('+value.toString()+'LL)';
  writeFileSync(driver,'#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t value=1234567;int32_t status=oreslang_scalar_entry(0,0,0,0,&value);return status!=0?19:(value!='+literal+'?17:0);}\n');
  for(const opt of ['-O0','-O2']){
    run('cc',['-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,driver,object,'-o',exe]);
    const actual=invoke(exe,[]);
    assert.equal(actual.status,status,c.id+' '+opt);
    assert.equal(actual.stdout.length,0,c.id);
    assert.equal(actual.stderr.length,0,c.id);
  }
}
let positives=0,negatives=0;
try{
  const control=cases.find(c=>c.id==='length-1-probe-0');
  assert.ok(control);
  execute(control,(BigInt(control.expectedReturn)+256n).toString(),17);
  for(const c of cases){
    if(c.expect==='reject'){
      writeFileSync(source,c.source);
      const r=invoke(compiler,['emit-object',source]);
      assert.ok(r.status>0,c.id);assert.equal(r.stdout.length,0,c.id);assert.ok(r.stderr.toString().trim(),c.id);
      execute(control,control.expectedReturn,0);
      negatives++;
    }else{
      assert.equal(c.expect,'accept');
      execute(c,c.expectedReturn,0);positives++;
    }
  }
  assert.equal(positives,314);assert.equal(negatives,4);
  console.log('CRANELIFT_SHARED_SELECTOR_PASS accepted='+positives+' rejected='+negatives+' native='+2*positives);
}finally{rmSync(dir,{recursive:true,force:true});}
