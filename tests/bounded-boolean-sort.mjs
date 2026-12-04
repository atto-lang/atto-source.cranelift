import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
const [arg]=process.argv.slice(2);assert.ok(arg);
const compiler=resolve(arg),dir=mkdtempSync(join(tmpdir(),'atto-clif-bool-'));
const src=join(dir,'guest.atto'),obj=join(dir,'guest.o'),exe=join(dir,'guest'),driver=join(dir,'driver.c');
writeFileSync(driver,'#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <errno.h>\nvoid atto_sequence_print_i64(int64_t v){printf("%lld\\n",(long long)v);}\nvoid atto_sequence_print_bool(int64_t v){if(v!=0&&v!=1)abort();puts(v?"true":"false");}\nextern int atto_sequence_run(int64_t);\nextern int atto_sequence_closed_main(void);\nint main(int argc,char**argv){if(argc==1)return atto_sequence_closed_main();if(argc!=2)return 99;char*end=0;errno=0;long long v=strtoll(argv[1],&end,10);if(errno||end==argv[1]||*end)return 99;return atto_sequence_run((int64_t)v);}\n');
function run(cmd,args){const r=spawnSync(cmd,args,{timeout:60000,maxBuffer:8*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;}
function ok(cmd,args){const r=run(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;}
function source(a,op,index=0,kind='bool'){return 'fnc selector(): int {return '+index+';} pub fnc main(): void {val Array<'+kind+'> slots = ['+a.join(',')+']; val int index = selector(); '+op+' '+a.map((_,i)=>'stdio.println(slots['+i+']);').join(' ')+' return;}';}
const output=a=>a.join('\n')+'\n';
const sorted=(a,d=false)=>{const ones=a.filter(Boolean).length;const b=[...Array(a.length-ones).fill(false),...Array(ones).fill(true)];return d?b.reverse():b;};
let guests=0,denials=0;
function guest(s,expected,extra=[],kind='bool'){
 writeFileSync(src,s);const bytes=ok(compiler,['emit-sequence-object',src]);
 assert.equal(bytes.subarray(0,4).toString('hex'),'7f454c46');writeFileSync(obj,bytes);
 assert.equal(ok('nm',['-u',obj]).toString().trim(),'U atto_sequence_print_'+kind);
 ok('cc',['-std=c11','-Wall','-Wextra','-Werror',driver,obj,'-o',exe]);
 for(const [args,status,stdout] of [[[],0,expected],...extra]){
  const r=run(exe,args);assert.equal(r.status,status);assert.equal(r.stdout.toString(),stdout);assert.equal(r.stderr.toString(),'');guests++;
 }
}
function reject(s,mode='emit-sequence-object'){writeFileSync(src,s);const r=run(compiler,[mode,src]);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);denials++;}
try{
 for(let n=1;n<=5;n++)for(let k=0;k<2**n;k++){
  const a=Array.from({length:n},(_,i)=>Boolean(k&(1<<i)));
  guest(source(a,'Boolean.sort(slots);'),output(sorted(a)));
  guest(source(a,'slots.sort_desc();'),output(sorted(a,true)));
 }
 const a=Array.from({length:16},(_,i)=>i%2===0);
 guest(source(a,'slots.sort();'),output(sorted(a)));
 const extra=[];for(let i=0;i<3;i++){const a=[true,false,true];a[i]=false;extra.push([[String(i)],0,output(sorted(a,true))]);}
 for(const i of ['-1','3','9223372036854775807','-9223372036854775808'])extra.push([[i],10,'']);
 guest(source([true,false,true],'slots[index] = false; slots.sort(); slots.sort_desc();',2),output([true,false,false]),extra);
 guest(source([3,-1,2],'Integer.sort(slots);',0,'int'),'-1\n2\n3\n',[],'i64');
 for(const op of ['Integer.sort(slots);','Boolean.sort(pair);','Boolean.sort(slots,slots);','slots.sort(index);','slots[index] = 0;','slots[index] = -1;','slots.sort_by(index);'])reject(source([true,false],op));
 reject(source([0,true],'slots.sort();'));reject(source([true,0],'slots.sort();',0,'int'));
 reject(source([true,false],'slots.sort();'),'emit-sequence-heap32-object-v1');
 reject(source([true,false],'slots.sort();').replace('val Array<bool> slots = [true,false]','const slots = tuple(true,false)'));
 reject(source(Array(17).fill(false),'slots.sort();'));
 assert.deepEqual([guests,denials],[134,12]);
 console.log('CLIF_BOOLEAN_SORT_PASS native_runs='+guests+' rejects='+denials);
}finally{rmSync(dir,{recursive:true,force:true});}
