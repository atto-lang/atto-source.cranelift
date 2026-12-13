import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
const raw=readFileSync(new URL('./fixtures/checked-i32-guarded-guest-v1.json',import.meta.url));
assert.equal(createHash('sha1').update('blob '+raw.length+'\0').update(raw).digest('hex'),'feb5b7b3ddeb226af4a96005c87be33821390470');
const f=JSON.parse(raw),compiler=resolve(process.argv[2]);
assert.equal(f.positive.length,10);assert.equal(f.negative.length,8);assert.equal(f.vectors.length,9);
const dir=mkdtempSync(join(tmpdir(),'clif-i32-'));
const source=join(dir,'guest.atto'),obj=join(dir,'guest.o'),host=join(dir,'host.c'),exe=join(dir,'guest');
writeFileSync(host,'#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\n#include <stdlib.h>\nextern int32_t atto_guest_main(int32_t);\nint main(int argc,char**argv){if(argc!=2)return 65;printf("%" PRId32 "\\n",atto_guest_main((int32_t)strtoimax(argv[1],0,10)));return 0;}\n');
function run(bin,args){const r=spawnSync(bin,args,{timeout:30000,maxBuffer:4*1024*1024});assert.ifError(r.error);return r;}
function emit(s,mode='emit-object-i32'){writeFileSync(source,s);return run(compiler,[mode,source]);}
function build(s,mode){const r=emit(s,mode);assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr.toString());assert.ok(r.stdout.length>0);writeFileSync(obj,r.stdout);const l=run('cc',['-std=c11','-O2','-Wall','-Wextra','-Werror',host,obj,'-o',exe]);assert.equal(l.status,0,l.stderr.toString());}
try{
 let values=0,traps=0,denials=0,staticDenials=0;
 for(const c of f.positive)for(const mode of ['emit-object-i32','emit-object-static-i32']){build(c.source,mode);for(let i=0;i<f.vectors.length;i++){let r=run(exe,[String(f.vectors[i])]);assert.equal(r.status,0,c.id);assert.equal(r.signal,null);assert.equal(r.stdout.toString(),String(c.expected[i])+'\n',c.id);values++;}}
 for(const c of f.negative){build(c.source);let r=run(exe,[String(c.overflowWitness)]);assert.equal(r.signal,'SIGILL',c.id);assert.equal(r.stdout.length,0,c.id);traps++;const d=emit(c.source,'emit-object-static-i32');assert.equal(d.status,1,c.id);assert.equal(d.signal,null);assert.equal(d.stdout.length,0);assert.match(d.stderr.toString(),/E_CHECKED_I32_UNPROVEN/);staticDenials++;}
 for(const s of ['pub fnc main(int x):i32{return x;}','pub fnc main(i32 x):int{return x;}','pub fnc main(i32 x):i32{return missing;}','pub fnc main(i32 x):i32{const i32 x=1;return x;}','pub fnc main(i32 x):i32{const i32 a=a;return a;}','pub fnc main(i32 x):i32{return 2147483648;}','pub fnc main(i32 x):i32{return -2147483649;}','pub fnc main(i32 x):i32{return f(x);}','pub fnc main(i32 x):i32{return x;} junk','pub fnc main(i32 x):i32{return '+'('.repeat(34)+'x'+')'.repeat(34)+';}']){let r=emit(s);assert.equal(r.status,1,s);assert.equal(r.signal,null,s);assert.equal(r.stdout.length,0,s);assert.match(r.stderr.toString(),/E_CHECKED_I32_SOURCE/);denials++;}
 assert.deepEqual([values,traps,denials,staticDenials],[180,8,10,8]);
 const eager=emit('pub fnc main(i32 x):i32{const i32 a=x+1;return x;}','emit-object-static-i32');assert.equal(eager.status,1);assert.equal(eager.stdout.length,0);assert.match(eager.stderr.toString(),/E_CHECKED_I32_UNPROVEN/);
 console.log('CLIF_GUARDED_I32_BOTH_PASS values=180 traps=8 source_denials=10 static_denials=8');
}finally{rmSync(dir,{recursive:true,force:true});}
