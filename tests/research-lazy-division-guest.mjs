import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync,readFileSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
const bytes=readFileSync(new URL('./fixtures/research-lazy-division-corpus-v1.json',import.meta.url));
assert.equal(createHash('sha1').update('blob '+bytes.length+'\0').update(bytes).digest('hex'),'327ce5e87e0dfee41702c7595cf422ecccd1ba40');
const corpus=JSON.parse(bytes);
assert.equal(corpus.cases.length,72);
const dir=mkdtempSync(join(tmpdir(),'atto-lazy-division-'));
const invoke=(cmd,args)=>{const r=spawnSync(cmd,args,{cwd:dir,encoding:'utf8',timeout:60000,maxBuffer:8*1024*1024});assert.ifError(r.error);return r;};
const run=(cmd,args)=>{const r=invoke(cmd,args);assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr);return r.stdout;};
const literal=n=>n==='-9223372036854775808'?'(-9223372036854775807 - 1)': '('+n+')';
const wrapper='pub fnc main(): int { return 0; }';
assert.equal(corpus.source.split(wrapper).length,2);
const guestSource=c=>corpus.source.replace(wrapper,'pub fnc main(): int { return choose('+[c.flag,c.a,c.b].map(literal).join(',')+'); }');
// Single-entry ABI adaptation, not original multi-function source qualification.
try{
 assert.equal(process.argv.length,3,'supply actual compiler path');
 const compiler=resolve(process.argv[2]);
 const m=/^\/\/ oreslang:checked-i64-v1\npub fnc choose\(int flag, int a, int b\): int \{ return flag eq 0 \? 42 : a \/ b; \}\npub fnc main\(\): int \{ return 0; \}\n$/.exec(corpus.source);
 assert.ok(m,'canonical shape drift');
 const source='// oreslang:checked-i64-v1\npub fnc main(int flag, int a, int b): int { return flag eq 0 ? 42 : a / b; }\n';
 const src=join(dir,'guest.atto'),artifact=join(dir,'guest.o'),host=join(dir,'observer.c');
 writeFileSync(src,source);
 const emitted=spawnSync(compiler,['emit-object',src],{cwd:dir,timeout:60000,maxBuffer:8*1024*1024});
 assert.ifError(emitted.error);assert.equal(emitted.signal,null);assert.equal(emitted.status,0,emitted.stderr.toString());assert.ok(emitted.stdout.length);assert.equal(emitted.stderr.length,0);
 writeFileSync(artifact,emitted.stdout);
 writeFileSync(host,'#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(int argc,char **argv){if(argc!=4)return 65;int64_t out=1234567;int32_t status=oreslang_scalar_entry(strtoimax(argv[1],0,10),strtoimax(argv[2],0,10),strtoimax(argv[3],0,10),0,&out);printf("%" PRId32 " %" PRId64 "\\n",status,out);return 0;}\n');
 for(const opt of ['-O0','-O2']){
  const exe=join(dir,'guest'+opt);
  run('cc',['-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,host,artifact,'-o',exe]);
  let values=0,traps=0;
  for(const c of corpus.cases){
   const r=invoke(exe,[c.flag,c.a,c.b]);
   assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr);assert.equal(r.stderr,'');if(c.fault){assert.equal(r.stdout,(c.fault==='division_by_zero'?'2':'1')+' 1234567\n');traps++;}else{assert.equal(r.stdout,'0 '+c.expected+'\n');values++;}
  }
  assert.equal(values,65);assert.equal(traps,7);
 }
 console.log('ADAPTED_GUEST values=130 faults=14; not exact original multi-function source');
}finally{rmSync(dir,{recursive:true,force:true});}
