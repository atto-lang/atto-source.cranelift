import assert from 'node:assert/strict';
import {arenaPolicyBatches} from './arena-policy-differential-v1.mjs';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {spawnSync} from 'node:child_process';
const compiler=resolve(process.env.ATTOC||'target/release/orescranelift');
const policy=['stdlib/policy/core/arena_limits.atto','stdlib/policy/alloc/arena_lifecycle.atto'].map(p=>readFileSync(new URL('../'+p,import.meta.url),'utf8')).join('\n');
const root=mkdtempSync(join(tmpdir(),'atto-differential-'));
function run(cmd,args){const p=spawnSync(cmd,args,{timeout:60000,maxBuffer:32*1024*1024});assert.equal(p.status,0,String(p.stderr)||String(p.error));return p.stdout;}
let cases=0,batches=0;
try {
 for(const batch of arenaPolicyBatches()){
  const file=join(root,'guest.atto'),obj=join(root,'guest.o'),host=join(root,'observer.c'),bin=join(root,'observer');
  writeFileSync(file,policy+'\n'+batch.source);
  assert.equal(String(run(compiler,['run',file])).trim(),'100','JIT batch '+batch.start);
  writeFileSync(obj,run(compiler,['emit-object',file]));
  writeFileSync(host,'#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-1;assert(oreslang_scalar_entry(0,0,0,0,&out)==0 && out==100);return 0;}\n');
  run('cc',['-std=c11','-Wall','-Wextra','-Werror','-O2',host,obj,'-o',bin]);run(bin,[]);
  cases+=batch.count;batches++;
 }
 assert.equal(cases,352);assert.equal(batches,22);
 console.log('ARENA_POLICY_DIFFERENTIAL_CRANELIFT_PASS cases=352 jit_batches=22 aot_batches=22');
}finally{rmSync(root,{recursive:true,force:true});}
