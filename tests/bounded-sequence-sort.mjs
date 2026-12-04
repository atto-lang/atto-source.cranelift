import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,readFileSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {createHash} from 'node:crypto';
const [compilerArg,fixtureArg]=process.argv.slice(2);assert.ok(compilerArg&&fixtureArg);
const compiler=resolve(compilerArg),fx=resolve(fixtureArg),tmp=mkdtempSync(join(tmpdir(),'atto-clif-sort-'));
const input=join(tmp,'guest.atto'),obj=join(tmp,'guest.o'),exe=join(tmp,'guest'),driver=join(tmp,'driver.c');
writeFileSync(driver,'#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <errno.h>\nvoid atto_sequence_print_i64(int64_t v){printf("%lld\\n",(long long)v);}\nextern int atto_sequence_run(int64_t);extern int atto_sequence_closed_main(void);\nint main(int argc,char**argv){if(argc==1)return atto_sequence_closed_main();if(argc!=2)return 99;char*end=0;errno=0;long long v=strtoll(argv[1],&end,10);if(errno||end==argv[1]||*end)return 99;return atto_sequence_run((int64_t)v);}\n');
function run(cmd,args){const r=spawnSync(cmd,args,{timeout:60000,maxBuffer:8*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;}
function ok(cmd,args){const r=run(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;}
function source(xs,op,extra='',decl='val Array<int> slots'){
 const seq=decl.startsWith('val')?'['+xs.join(',')+']':'tuple('+xs.join(',')+')';
 return `fnc selector(): int {return 0;} pub fnc main(): void {${decl} = ${seq}; val int index = selector(); ${extra}${op} ${xs.map((_,i)=>`stdio.println(slots[${i}]);`).join(' ')} return;}`;
}
const oracle=(xs,desc=false)=>xs.slice().sort((a,b)=>a===b?0:(a<b?-1:1)*(desc?-1:1)).join('\n')+'\n';
let native=0,rejects=0,pinned=0;
function guest(src,expected,extra=[]){
 writeFileSync(input,src);const bytes=ok(compiler,['emit-sequence-object',input]);
 assert.equal(bytes.subarray(0,4).toString('hex'),'7f454c46');writeFileSync(obj,bytes);
 assert.match(ok('nm',['-u',obj]).toString().trim(),/^U atto_sequence_print_i64$/);
 ok('cc',[driver,obj,'-o',exe]);
 for(const [args,status,stdout] of [[[],0,expected],...extra]){const r=run(exe,args);assert.equal(r.status,status);assert.equal(r.stdout.toString(),stdout);assert.equal(r.stderr.toString(),'');native++;}
}
function reject(src){writeFileSync(input,src);const r=run(compiler,['emit-sequence-object',input]);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);rejects++;}
function pin(id,sha){const b=readFileSync(join(fx,id+'.atto'));assert.equal(createHash('sha1').update('blob '+b.length+'\0').update(b).digest('hex'),sha);pinned++;return b.toString('utf8');}
try{
 for(let n=1,p=3;n<=3;n++,p*=3)for(let k=0;k<p;k++){
  let x=k;const a=[];for(let j=0;j<n;j++){a.push(BigInt(x%3-1));x=Math.floor(x/3);}
  guest(source(a,'Integer.sort(slots);'),oracle(a));guest(source(a,'slots.sort_desc();'),oracle(a,true));
 }
 const x=[9223372036854775807n,-9223372036854775808n,0n,-1n,2n,1n,4n,3n,6n,5n,8n,7n,10n,9n,-9n,0n];
 guest(source(x,'slots.sort();'),oracle(x));const a=[3n,1n,2n];const ext=[];
 for(let i=0;i<3;i++){const u=a.slice();u[i]=-7n;ext.push([[String(i)],0,oracle(u,true)]);}
 for(const i of ['-1','3','9223372036854775807','-9223372036854775808'])ext.push([[i],10,'']);
 guest(source(a,'Integer.sort(slots); slots.sort_desc();','slots[index] = -7; '),'2\n1\n-7\n',ext);
 guest(source(a,''),'3\n1\n2\n');guest(source(a,'','','const slots'),'3\n1\n2\n');
 guest(pin('bounded-i64-static-ascending','511767f5b6be97278ffe634f4be7a478d93347a2'),'-1\n-1\n0\n2\n3\n');
 guest(pin('bounded-i64-generic-descending','fb47cbdb4eabdf5c0238419b797eedcc74355b77'),'3\n2\n0\n-1\n-1\n');
 reject(pin('bounded-i64-immutable-tuple-reject','23b7bde38805261606e69a43999acc639b24b2e8'));
 for(const op of ['Integer.sort(pair);','Integer.sort(slots,slots);','Integer.sort();','Integer.sort_desc(slots);','Boolean.sort(slots);','slots.sort(index);','slots.sort_by(index);','slots.sort_desc(index);','slots.sort;','slots.sort(); slots.unknown();'])reject(source(a,op));
 for(const op of ['Integer.sort(slots);','slots.sort();','slots.sort_desc();'])reject(source(a,op,'','const slots'));
 reject(source(a,'slots.sort();','','val Array<bool> slots'));
 assert.deepEqual([native,rejects,pinned],[91,15,3]);
 console.log(`CLIF_SORT_NATIVE_PASS native_runs=${native} compile_rejects=${rejects} shared_fixtures=${pinned}`);
}finally{rmSync(tmp,{recursive:true,force:true});}
