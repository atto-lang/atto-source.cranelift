import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {boundaryGuests} from '../contracts/queue-delivery-v1/boundary-guests.mjs';
const compiler=realpathSync(process.argv[2]);
const corpus=boundaryGuests(readFileSync('contracts/queue-delivery-v1/lease-guards.atto','utf8'));
assert.deepEqual([corpus.baselineCases,corpus.baselineGuests,corpus.admitted,corpus.controls,corpus.guests.length],[140,20,51,4,24]);
assert.equal(new Set(corpus.guests.map(g=>g.name)).size,24);
assert.equal(corpus.guests.filter(g=>g.expected===42n).length,20);
assert.equal(corpus.guests.filter(g=>g.expected===1n).length,4);
let digest=0xcbf29ce484222325n;
for(const g of corpus.guests){
  assert.match(g.name,/^[a-z_]+-[0-6](?:-wrong-oracle)?$/);
  assert.equal(g.expected,g.name.endsWith('-wrong-oracle')?1n:42n);
  assert.equal(g.cases,7);
  for(const byte of Buffer.from(g.name+'\0'+g.expected+'\0'+g.source+'\0'))digest=BigInt.asUintN(64,(digest^BigInt(byte))*0x100000001b3n);
}
assert.equal(digest.toString(16),'1f8cea124e320fac');
for(const g of corpus.guests){
  const dir=mkdtempSync(join(tmpdir(),'atto-cranelift-queue-'));
  try{
    const input=join(dir,'main.atto');writeFileSync(input,g.source);
    const p=spawnSync(compiler,['run',input],{encoding:'utf8',timeout:30000,maxBuffer:8*1024*1024});
    assert.ok(!p.error&&!p.signal,g.name+' infrastructure: '+(p.error??p.signal));
    assert.equal(p.status,0,g.name+': '+p.stderr);
    assert.equal(p.stdout,g.expected+'\n',g.name+' full-width result');
    assert.equal(p.stderr,'',g.name+' unexpected diagnostic');
  }finally{rmSync(dir,{recursive:true,force:true});}
}
console.log('QUEUE_LEASE_CRANELIFT_BOUNDARY_PASS cases=140 admitted=51 guests=20 wrong_oracle_controls=4 digest='+digest.toString(16));
