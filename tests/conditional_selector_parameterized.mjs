// Independent single-entry native ABI qualification. This is NOT the
// original multi-function canonical corpus qualification.
import assert from 'node:assert/strict';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
import {selectorCases} from './fixtures/conditional-return-selector-corpus.mjs';
assert.equal(process.argv.length,3);
const compiler=resolve(process.argv[2]),cases=selectorCases();
assert.equal(cases.length,318);
const dir=mkdtempSync(join(tmpdir(),'cranelift-parameterized-selector-'));
const src=join(dir,'guest.atto'),obj=join(dir,'guest.o'),driver=join(dir,'driver.c'),exe=join(dir,'guest');
const literal=v=>BigInt(v)===-(1n<<63n)?'INT64_MIN':'('+BigInt(v).toString()+'LL)';
function invoke(cmd,args){const r=spawnSync(cmd,args,{cwd:dir,timeout:30000,maxBuffer:8*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;}
function run(cmd,args){const r=invoke(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;}
function adapt(c){
  const m=/^fnc choose\(int candidate\): int \{ ([^\n]+) \}\npub fnc main\(\): int \{ return choose\((-?\d+)\); \}\n$/.exec(c.source);
  assert.ok(m,c.id+' canonical shape drift');
  return {source:'pub fnc main(int candidate): int { '+m[1]+' }\n',operand:BigInt(m[2])};
}
function execute(c,expected,want=0){
  writeFileSync(src,c.source);
  const emitted=invoke(compiler,['emit-object',src]);
  assert.equal(emitted.status,0,c.id+': '+emitted.stderr.toString());
  assert.ok(emitted.stdout.length,c.id);assert.equal(emitted.stderr.length,0,c.id);
  writeFileSync(obj,emitted.stdout);
  writeFileSync(driver,'#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t value=1234567;int32_t status=oreslang_scalar_entry('+literal(c.operand)+',0,0,0,&value);return status!=0?19:(value!='+literal(expected)+'?17:0);}\n');
  for(const opt of ['-O0','-O2']){
    run('cc',['-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,driver,obj,'-o',exe]);
    const result=invoke(exe,[]);
    assert.equal(result.status,want,c.id+' '+opt);
    assert.equal(result.stdout.length,0,c.id);assert.equal(result.stderr.length,0,c.id);
  }
}
let shared=0,rejected=0,dense=0;
try{
  const control=cases.find(c=>c.id==='length-1-probe-0');
  assert.ok(control);
  execute({...adapt(control),id:control.id},BigInt(control.expectedReturn)+256n,17);
  for(const c of cases){
    if(c.expect==='reject'){
      // Retain the original negative source, no adaptation.
      writeFileSync(src,c.source);
      const r=invoke(compiler,['emit-object',src]);
      assert.ok(r.status>0,c.id);assert.equal(r.stdout.length,0,c.id);assert.ok(r.stderr.toString().trim(),c.id);
      execute({...adapt(control),id:c.id+' recovery'},control.expectedReturn);
      rejected++;
    }else{
      assert.equal(c.expect,'accept');
      execute({...adapt(c),id:c.id},c.expectedReturn);shared++;
    }
  }
  // Force both words, cross a residue wrap, and exercise signed endpoints.
  const min=-(1n<<63n),max=(1n<<63n)-1n;
  for(const lo of [min,-65n,-1n,0n,63n,max-127n]){
    const keys=[0n,1n,7n,31n,63n,64n,95n,127n].map(x=>lo+x);
    const probes=new Set([...keys,lo+2n,lo+62n,lo+126n]);
    if(lo>min)probes.add(lo-1n);
    if(lo+127n<max)probes.add(lo+128n);
    for(const x of probes){
      execute({id:'dense-'+lo+'-'+x,source:'pub fnc main(int candidate): int { return?=['+keys.join(',')+'] candidate; return -999999; }',operand:x},keys.includes(x)?x:-999999n);
      dense++;
    }
  }
  assert.equal(shared,314);assert.equal(rejected,4);assert.equal(dense,76);
  console.log('CRANELIFT_PARAMETERIZED_SELECTOR_PASS adapted='+shared+' rejected='+rejected+' dense='+dense+' native='+2*(shared+dense)+' ORIGINAL_MULTI_FUNCTION_NOT_QUALIFIED');
}finally{rmSync(dir,{recursive:true,force:true});}
