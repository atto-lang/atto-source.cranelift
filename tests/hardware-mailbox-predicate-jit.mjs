// Real Cranelift native JIT guest execution, not full AOT.
import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
const bytes=readFileSync(new URL('./fixtures/hardware-mailbox-predicate-v1.json',import.meta.url));
assert.equal(createHash('sha1').update('blob '+bytes.length+'\0').update(bytes).digest('hex'),'97b232054b6c68675c1fe49a293754ff46f0a0b5');
const corpus=JSON.parse(bytes), compiler=resolve(process.env.ATTO_CRANELIFT||'target/debug/orescranelift');
const named=process.argv[2]==='--named';
assert.ok(process.argv.length===2||(named&&process.argv.length===3),'expected optional --named');
const names={
 out_valid:'Integer.bit_and(Integer.bit_xor(1,rst),nonempty)',
 pop:'Integer.bit_and(Integer.bit_and(Integer.bit_xor(1,rst),nonempty),ready)',
 put:'Integer.bit_and(Integer.bit_and(Integer.bit_xor(1,rst),valid),Integer.bit_or(Integer.bit_xor(1,full),Integer.bit_and(nonempty,ready)))'
};
const dir=mkdtempSync(join(tmpdir(),'cranelift-mailbox-'));
try{
 let cases=0;
 for(const row of corpus.rows)for(const [name,expr] of Object.entries(corpus.formulas)){
  const input=join(dir,'main.atto');
  writeFileSync(input,'fnc main():int{return '+(named?names[name]:expr).replace(/\b(?:rst|valid|full|nonempty|ready)\b/g,k=>{assert.ok(Object.hasOwn(row.inputs,k));return String(row.inputs[k]);})+';}');
  const r=spawnSync(compiler,['run',input],{cwd:dir,encoding:'utf8',timeout:30000});
  assert.ifError(r.error);assert.equal(r.signal,null);assert.equal(r.status,0,name+' '+JSON.stringify(row.inputs)+' '+r.stderr);assert.equal(r.stderr,'');
  assert.equal(r.stdout,String(row.expected[name])+'\n',name+' '+JSON.stringify(row.inputs));
  cases++;if(cases===1)assert.throws(()=>assert.equal(r.stdout,String(row.expected[name]^1)+'\n'),assert.AssertionError);
 }
 assert.equal(cases,96);console.log('HARDWARE_MAILBOX_CRANELIFT_'+(named?'NAMED':'INFIX')+'_JIT_PASS cases=96 mutant=1');
}finally{rmSync(dir,{recursive:true,force:true});}
