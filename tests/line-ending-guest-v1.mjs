import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
const corpus=JSON.parse(readFileSync(new URL('./fixtures/line-ending-guest-v1.json',import.meta.url),'utf8'));
assert.equal(corpus.schema,'atto-line-ending-guest-v1');
assert.equal(corpus.status,'TEST_PLAN_NOT_EXECUTED');
assert.equal(corpus.cases.length,12);
assert.equal(new Set(corpus.cases.map(c=>c.id)).size,12);
const compiler=resolve(process.argv[2]??'target/release/orescranelift');
const scratch=mkdtempSync(join(tmpdir(),'atto-cranelift-line-endings-'));
let positive=0,negative=0;
function invoke(mode,path){
  const r=spawnSync(compiler,[mode,path],{timeout:15000,maxBuffer:1048576});
  assert.ifError(r.error);
  assert.equal(r.signal,null,path);
  return r;
}
try{
  for(const c of corpus.cases){
    assert.match(c.id,/^[a-z-]+$/);
    assert.match(c.sourceHex,/^(?:[0-7][0-9a-f])+$/);
    const path=join(scratch,c.id+'.atto');
    writeFileSync(path,Buffer.from(c.sourceHex,'hex'));
    if(c.expected.kind==='return'){
      assert.equal(c.expected.value,42,c.id);
      const r=invoke('run',path);
      assert.equal(r.status,0,c.id+' '+r.stderr.toString());
      assert.equal(r.stdout.toString().trim(),'42',c.id);
      positive++;
    }else{
      assert.deepEqual(c.expected,{kind:'reject',phase:'compile'});
      const r=invoke('emit-object',path);
      assert.equal(r.status,1,c.id);
      assert.match(r.stderr.toString(),/unterminated block comment/i,c.id);
      assert.equal(r.stdout.length,0,c.id);
      negative++;
    }
  }
  assert.equal(positive,9);assert.equal(negative,3);
  console.log(JSON.stringify({positive,negative}));
}finally{rmSync(scratch,{recursive:true,force:true});}
