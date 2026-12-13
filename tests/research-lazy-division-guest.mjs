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
assert.equal(new Set(corpus.cases.map(c=>[c.flag,c.a,c.b].join(','))).size,72);
// Check the corpus independently before invoking the compiler. In particular,
// an unrecognized fault label must never be interpreted as integer overflow.
const lo=-(1n<<63n),hi=(1n<<63n)-1n;
const parseI64=s=>{assert.equal(typeof s,'string');assert.match(s,/^(?:0|-?[1-9][0-9]*)$/);const n=BigInt(s);assert.ok(n>=lo&&n<=hi);return n;};
for(const c of corpus.cases){
 assert.deepEqual(Object.keys(c).sort(),['a','b','expected','fault','flag']);
 const flag=parseI64(c.flag),a=parseI64(c.a),b=parseI64(c.b);
 const fault=flag===0n?null:b===0n?'division_by_zero':a===lo&&b===-1n?'integer_overflow':null;
 assert.equal(c.fault,fault);
 assert.equal(c.expected,fault===null?(flag===0n?42n:a/b).toString():null);
}

const dir=mkdtempSync(join(tmpdir(),'atto-lazy-division-'));
const invoke=(cmd,args)=>{const r=spawnSync(cmd,args,{cwd:dir,encoding:'utf8',timeout:60000,maxBuffer:8*1024*1024});assert.ifError(r.error);return r;};
const run=(cmd,args)=>{const r=invoke(cmd,args);assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr);return r.stdout;};
const wrapper='pub fnc main(): int { return 0; }';
assert.equal(corpus.source.split(wrapper).length,2);
const literal=n=>n==='-9223372036854775808'?'(-9223372036854775807 - 1)': '('+n+')';
// Retain the exact choose helper. The linked AOT profile requires nullary main,
// so compile each row with only the entry body specialized to its arguments.
try {
 assert.equal(process.argv.length,3,'supply actual compiler path');
 const compiler=resolve(process.argv[2]);
 assert.match(corpus.source,/^\/\/ oreslang:checked-i64-v1\npub fnc choose\(int flag, int a, int b\): int \{ return flag eq 0 \? 42 : a \/ b; \}\npub fnc main\(\): int \{ return 0; \}\n$/);
 const src=join(dir,'guest.atto'),artifact=join(dir,'guest.o'),host=join(dir,'observer.c');
 writeFileSync(host,'#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=1234567;int32_t status=oreslang_scalar_entry(0,0,0,0,&out);printf("%" PRId32 " %" PRId64 "\\n",status,out);return 0;}\n');
 const totals=new Map([['-O0',{values:0,faults:0}],['-O2',{values:0,faults:0}]]);
 let emittedCount=0;
 for (const c of corpus.cases) {
  const args=[c.flag,c.a,c.b].map(literal).join(',');
  writeFileSync(src,corpus.source.replace(wrapper,'pub fnc main(): int { return choose('+args+'); }'));
  const emitted=spawnSync(compiler,['emit-object',src],{cwd:dir,timeout:60000,maxBuffer:8*1024*1024});
  assert.ifError(emitted.error);assert.equal(emitted.signal,null);assert.equal(emitted.status,0,args+': '+emitted.stderr.toString());assert.ok(emitted.stdout.length);assert.equal(emitted.stderr.length,0);
  writeFileSync(artifact,emitted.stdout);
  emittedCount++;
  for (const [opt,total] of totals) {
   const exe=join(dir,'guest'+opt);
   run('cc',['-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,host,artifact,'-o',exe]);
   const r=invoke(exe,[]);
   assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr);assert.equal(r.stderr,'');
   if(c.fault){assert.equal(r.stdout,(c.fault==='division_by_zero'?'2':'1')+' 1234567\n',args);total.faults++;}
   else {assert.equal(r.stdout,'0 '+c.expected+'\n',args);total.values++;}
  }
 }
 assert.equal(emittedCount,72);
 for(const total of totals.values()){assert.equal(total.values,65);assert.equal(total.faults,7);}
 console.log('ADAPTED_GUEST objects=72 values=130 faults=14; original helper and nullary linked entries');
}finally{rmSync(dir,{recursive:true,force:true});}
