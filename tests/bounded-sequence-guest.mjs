import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
const [compilerArg,fixtureArg]=process.argv.slice(2);
const compiler=resolve(compilerArg),root=resolve(fixtureArg);
const manifest=JSON.parse(readFileSync(join(root,'manifest.json'),'utf8'));assert.equal(manifest.cases.length,12);
const dir=mkdtempSync(join(tmpdir(),'atto-clif-sequence-'));
const run=(cmd,args)=>{const r=spawnSync(cmd,args,{timeout:60000,maxBuffer:2*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;};
const ok=(cmd,args)=>{const r=run(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;};
const driver=join(dir,'driver.c');
writeFileSync(driver,'#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <errno.h>\nvoid atto_sequence_print_i64(int64_t v){printf("%lld\\n",(long long)v);}\nextern int atto_sequence_run(int64_t);\nextern int atto_sequence_closed_main(void);\nint main(int argc,char**argv){if(argc==1)return atto_sequence_closed_main();if(argc!=2)return 99;char*end=0;errno=0;long long v=strtoll(argv[1],&end,10);if(errno||end==argv[1]||*end)return 99;return atto_sequence_run((int64_t)v);}\n');
const inputs=[...Array.from({length:41},(_,i)=>BigInt(i-20)),-9223372036854775808n,-4294967296n,-2147483649n,-256n,255n,256n,2147483648n,4294967296n,9223372036854775807n];
let pos=0,neg=0,accepted=0,rejected=0;
try{
 for(const c of manifest.cases){
  assert.match(c.id,/^[a-z0-9-]+$/);assert.equal(c.path,c.id+'.atto');
  const source=join(root,c.path),bytes=readFileSync(source);
  assert.equal(createHash('sha1').update('blob '+bytes.length+'\0').update(bytes).digest('hex'),c.blob);
  const object=ok(compiler,['emit-sequence-object',source]);assert.equal(object.subarray(0,4).toString('hex'),'7f454c46');
  const o=join(dir,c.id+'.o'),exe=join(dir,c.id);writeFileSync(o,object);
  const symbols=ok('nm',['-u',o]).toString().trim();
  assert.ok(symbols===''||/^\s*U atto_sequence_print_i64$/.test(symbols),symbols);
  ok('cc',[driver,o,'-o',exe]);const g=run(exe,[]);assert.equal(g.stderr.toString(),'');
  if(c.expected.kind==='stdout'){assert.equal(g.status,0);assert.equal(g.stdout.toString(),c.expected.value);pos++;}
  else{assert.equal(g.status,10);assert.equal(g.stdout.toString(),c.expected.stdoutBeforeFailure);neg++;}
  console.log(JSON.stringify({id:c.id,object_sha256:createHash('sha256').update(object).digest('hex'),elf_sha256:createHash('sha256').update(readFileSync(exe)).digest('hex'),status:g.status}));
  if(c.expected.kind==='stdout')for(const i of inputs){
   const r=run(exe,[String(i)]);assert.equal(r.stderr.toString(),'');let expected=null;
   if(c.id==='array-write-frame'&&i>=0n&&i<3n){const a=[11,22,33];a[Number(i)]=42;expected=[a[0],42,a[2]].join('\n')+'\n';}
   if(c.id==='tuple-dynamic-read'&&i>=0n&&i<2n)expected=[11,42][Number(i)]+'\n';
   if(expected===null){assert.equal(r.status,10);assert.equal(r.stdout.toString(),'');rejected++;}
   else{assert.equal(r.status,0);assert.equal(r.stdout.toString(),expected);accepted++;}
  }
 }
 assert.deepEqual([pos,neg,accepted,rejected],[2,10,5,95]);
 console.log('CRANELIFT_SEQUENCE_NATIVE_PASS closed=12 external=100 accepted=5 rejected=95');
}finally{rmSync(dir,{recursive:true,force:true});}
