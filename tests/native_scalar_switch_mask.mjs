// Source -> production parser -> native Cranelift object -> C-linked guest.
// No JIT fallback. nm screens undefined guest symbols, not whole-process GC.
import assert from 'node:assert/strict';
import {mkdtemp, writeFile, rm} from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const compiler=process.env.ATTO_CRANELIFT||'target/debug/orescranelift';
const min=-(1n<<63n),max=(1n<<63n)-1n;
const groups=[-130n,-64n,-1n,0n,61n,127n,min,max-127n]
 .map(lo=>[0n,1n,7n,31n,63n,64n,95n,127n].map(d=>lo+d));
groups.push([min,-128n,-64n,0n,64n,128n,256n,max]);
const dir=await mkdtemp(join(tmpdir(),'atto-clif-mask-'));
const source=join(dir,'guest.atto'), object=join(dir,'guest.o'), host=join(dir,'host.c'), binary=join(dir,'guest');
let probes=0, executions=0, negative=0;
function run(exe,args,encoding='utf8'){
 const r=spawnSync(exe,args,{encoding,timeout:60000});
 assert.ifError(r.error);assert.equal(r.signal,null);return r;
}
function ok(exe,args,encoding='utf8'){
 const r=run(exe,args,encoding);
 assert.equal(r.status,0,String(r.stderr));return r.stdout;
}
function c64(x){return x===min?'INT64_MIN':x===max?'INT64_MAX':x<0n?'(-INT64_C('+(-x)+'))':'INT64_C('+x+')';}
async function guest(src, cases, mask){
 await writeFile(source,src);
 const clif=ok(compiler,['ir',source]);
 assert.equal(/\bushr\b/.test(clif),mask,clif);
 const bytes=ok(compiler,['emit-object',source],null);
 assert(bytes.length>0);
 assert.deepEqual(ok(compiler,['emit-object',source],null),bytes);
 await writeFile(object,bytes);
 assert.equal(ok('nm',['-u',object]).trim(),'','unexpected undefined guest symbol');
 const checks=cases.map(([x,status,want])=>'{ int64_t out=INT64_C(999); int32_t s=oreslang_scalar_entry('+c64(x)+',0,0,0,&out); assert(s=='+status+' && out=='+c64(want)+'); }').join('\n');
 await writeFile(host,'#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){\n'+checks+'\nreturn 0;}\n');
 for(const opt of ['-O0','-O2']){
   ok('cc',['-std=c11','-Wall','-Wextra','-Werror',opt,host,object,'-o',binary]);
   ok(binary,[]);executions++;
 }
 probes+=cases.length;
}
try{
 for(const [i,labels] of groups.entries()){
   const lo=labels[0],hi=labels.at(-1);
   const body='case '+labels.join(', ')+': return 42; default: return 17;';
   const src='pub fnc main(int v):int { '+(i%2?'switch v over { '+body+' }':'do switch v over '+body+' end;')+' }';
   const values=[...new Set([...labels,lo+2n,lo+62n,lo+65n,lo-1n,hi+1n,lo-128n,hi+128n,min,max])]
      .filter(x=>x>=min&&x<=max);
   await guest(src,values.map(x=>[x,0,labels.includes(x)?42n:17n]),i<8);
 }
 await guest('pub fnc main(int v):int { do switch v + 1 over case 7, 8: return 42; default: return 17; end; }',[[6n,0,42n],[max,1,999n]],false);
 await guest('pub fnc main(int v):int { switch v over { case '+max+': return 42; default: return v+1; } }',[[max,0,42n],[5n,0,6n]],false);
 for(const body of [
   'switch v over case 7: return 42; default: return 0; end;',
   'do switch v over case 7, 7: return 42; default: return 0; end;',
   'do switch v over case 7: return 42; case 7: return 0; default: return 0; end;',
   'do switch v over case 7: return 42; end;',
   'do switch v over case v < 5: return 42; default: return 0; end;',
   'do switch v over case 7: return 42; default: return 0; end; return 1;',
   'do switch v over case 9223372036854775808: return 42; default: return 0; end;',
   'switch v over { case 7: return 42; default: return 0; end; }'
 ]){
   await writeFile(source,'pub fnc main(int v):int { '+body+' }');
   const r=run(compiler,['emit-object',source],null);
   assert.equal(r.status,1,String(r.stderr));assert.equal(r.stdout.length,0);
   assert(r.stderr.length>0);negative++;
 }
 assert.equal(probes,145);assert.equal(executions,22);assert.equal(negative,8);
 console.log('CRANELIFT_SWITCH_NATIVE_PASS probes=145 executions=22 negative=8');
}finally{await rm(dir,{recursive:true,force:true});}
