// HOST_ONLY: negative controls against the actual registry, not a reimplementation.
import assert from 'node:assert/strict';
import {mkdtempSync,mkdirSync,copyFileSync,readFileSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';
const file='src/pool_retirement_registry_v1.rs';
const test='tests/physical_retirement_observer_race_v1.rs';
const original=readFileSync(file,'utf8');
const gate=`if !clean
            || s.work != 0
            || s.io_bytes != 0
            || !s.handlers.is_empty()
            || s.physical_failed
            || s.physical.iter().any(|x| x.phase != PhysicalPhase::Free)
        {
            return Ok(false);
        }`;
const terminal='retirement_observer_races_last_receipt_or_quarantine';
const callback='blocked_callback_retains_debt_after_physical_settlement';
const controls=[
 ['cancel-refund','slot.phase = PhysicalPhase::Cancelled;\n        Ok(true)','let _=PhysicalPhase::Cancelled;slot.phase=PhysicalPhase::Free;Ok(true)',terminal],
 ['ignore-live-receipt',gate,gate.replace('|| s.physical.iter().any(|x| x.phase != PhysicalPhase::Free)',''),terminal],
 ['ignore-callback-debt',gate,'let _=clean; if s.physical_failed|| s.physical.iter().any(|x| x.phase != PhysicalPhase::Free){return Ok(false)}',callback]
];
function run(cmd,args,cwd){
 const r=spawnSync(cmd,args,{cwd,encoding:'utf8',timeout:90000,maxBuffer:4*1024*1024});
 assert.ifError(r.error);assert.equal(r.signal,null);return r;
}
const root=mkdtempSync(join(tmpdir(),'atto-rust-mutations-'));
try{
 for(const opt of ['0','2']){
  for(const [name,before,after,filter] of [['baseline',null,null,null],...controls]){
   const dest=join(root,opt+'-'+name);mkdirSync(join(dest,'src'),{recursive:true});mkdirSync(join(dest,'tests'));
   copyFileSync(test,join(dest,test));
   if(before!==null)assert.equal(original.split(before).length,2,'unique mutation anchor '+name);
   writeFileSync(join(dest,file),before===null?original:original.replace(before,after));
   const c=run('rustc',['--edition=2024','--test','-D','warnings','-C','overflow-checks=yes','-C','opt-level='+opt,test,'-o','suite'],dest);
   assert.equal(c.status,0,c.stdout+c.stderr);
   const args=filter?['--exact',filter,'--test-threads=1','--nocapture']:['--test-threads=1','--nocapture'];
   const r=run('./suite',args,dest),out=r.stdout+r.stderr;
   if(name==='baseline'){
    assert.equal(r.status,0,out);assert.match(out,/6 passed; 0 failed; 0 ignored/);
    assert.match(out,/CALLBACK_DEBT_RACE_PASS rounds=128/);assert.match(out,/LAST_RECEIPT_RACE_PASS rounds=256/);
   }else{
    assert.equal(r.status,101,out);assert.ok(out.includes(filter),out); assert.match(out,/failures:/); assert.match(out,/FAILED/);
    assert.match(out,/assertion failed: !r.try_retire\(\).unwrap\(\)|assertion failed: !before.unwrap\(\)/);
    assert.match(out,/0 passed; 1 failed; 0 ignored/);
    console.log('MUTATION_DETECTED '+name+' opt='+opt);
   }
  }
 }
 assert.equal(readFileSync(file,'utf8'),original);
 console.log('RUST_ACTUAL_MUTATIONS_PASS controls=6');
}finally{rmSync(root,{recursive:true,force:true});}
