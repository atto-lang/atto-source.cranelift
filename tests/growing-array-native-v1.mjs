import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {budgets,indices,histories,source,oracle,selfTest} from './growing-array-corpus-v1.mjs';
selfTest();const cli=resolve(process.argv[2]),root=mkdtempSync(join(tmpdir(),'atto-cl-array-'));
const run=(cmd,args,encoding='utf8')=>{const r=spawnSync(cmd,args,{encoding,timeout:30000});assert.ifError(r.error);assert.equal(r.signal,null);return r;};
const ok=(cmd,args,encoding)=>{const r=run(cmd,args,encoding);assert.equal(r.status,0,String(r.stderr));return r;};
const check=(r,e)=>{assert.equal(r.status,e.status,r.stderr);assert.equal(r.stdout,e.stdout);assert.equal(r.stderr,'');};
let direct=0,calls=0,rejected=0;
try{
 const src=join(root,'main.atto'),obj=join(root,'guest.o'),bin=join(root,'guest'),driver=join(root,'driver.c');
 writeFileSync(driver,'#include <stdint.h>\n#include <stdlib.h>\n#include <stdio.h>\nextern int atto_growing_array_run(int64_t,int);extern int atto_growing_array_closed_main(void);\nvoid atto_sequence_print_i64(int64_t v){printf("%lld\\n",(long long)v);}\nint main(int argc,char**argv){if(argc==1)return atto_growing_array_closed_main();if(argc!=3)return 99;int64_t i=strtoll(argv[1],0,10);int b=atoi(argv[2]);int first=atto_growing_array_run(i,b);int second=atto_growing_array_run(i,b);return first==second?first:98;}\n');
 for(const fixture of histories()){
  writeFileSync(src,source(fixture));const bytes=ok(cli,['emit-growing-array-object-v1',src],null).stdout;assert.equal(bytes.subarray(0,4).toString('hex'),'7f454c46');writeFileSync(obj,bytes);
  assert.equal(ok('nm',['-u',obj]).stdout.trim(),'U atto_sequence_print_i64');
  ok('cc',['-std=c11','-Wall','-Wextra','-Werror',driver,obj,'-o',bin]);check(run(bin,[]),oracle(fixture.ops,fixture.selected,248));direct++;
  for(const b of budgets)for(const i of indices){const e=oracle(fixture.ops,i,b);check(run(bin,[String(i),String(b)]),{status:e.status,stdout:e.stdout.repeat(2)});calls+=2;}
 }
 for(const op of ['v.add(true);','let mut Array<int> alias=v;','v.set(0,true);','v.add(9223372036854775808);','v.add(-9223372036854775809);']){
  writeFileSync(src,source({selected:0n,ops:[['size']]}).replace('stdio.println(v.size);',op));const r=run(cli,['emit-growing-array-object-v1',src],null);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);rejected++;
 }
 writeFileSync(src,source({selected:0n,ops:[['size']]}));const ordinary=run(cli,['emit-object',src],null);assert.notEqual(ordinary.status,0);assert.equal(ordinary.stdout.length,0);
 assert.equal(direct,16);assert.equal(calls,2112);assert.equal(rejected,5);console.log('CL_ARRAY_GUEST_PASS direct='+direct+' calls='+calls+' rejects='+rejected);
}finally{rmSync(root,{recursive:true,force:true});}
