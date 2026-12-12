import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const compiler=realpathSync(process.argv[2]);
const source=readFileSync('contracts/queue-delivery-v1/lease-guards.atto','utf8');
const pairs=[["if now < watermark { return 0; }","if now < 0 - 1 { return 0; }"],["if deadline > now { return 0; }","if deadline > now + 1 { return 0; }"],["if now < deadline {","if now < deadline + 1 {"],["if token eq epoch {","if token > 0 {"],["if deadline < proposed { return 1; }","if deadline < proposed + 1 { return 1; }"]];
const cases=[['base',source,42]];
for(const [i,[needle,replacement]] of pairs.entries()){
  assert.equal(source.split(needle).length,2,`mutation ${i} must match exactly once`);
  cases.push([`mutant-${i}`,source.replace(needle,replacement),1]);
}
const dir=mkdtempSync(join(tmpdir(),'atto-queue-'));
try{
  for(const [name,text,expected] of cases){
    const input=join(dir,name+'.atto');
    writeFileSync(input,text);
    const result=spawnSync(compiler,['run',input],{encoding:'utf8',timeout:10000,maxBuffer:1024*1024});
    assert.ok(!result.error&&!result.signal,`${name}: infrastructure failure`);
    assert.equal(result.status,0,`${name}: compiler failed: ${result.stderr}`);
    assert.equal(result.stdout,`${expected}\n`,name);
  }
}finally{rmSync(dir,{recursive:true,force:true});}
console.log('QUEUE_DELIVERY_SCALAR_PASS cases=27 mutants=5');
