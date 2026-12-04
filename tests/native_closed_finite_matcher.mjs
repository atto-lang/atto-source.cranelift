import assert from 'node:assert/strict';
import {mkdtemp,writeFile,rm} from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const compiler=process.env.ATTO_CRANELIFT||'target/debug/orescranelift';
const dir=await mkdtemp(join(tmpdir(),'atto-clif-matcher-'));
const src=join(dir,'guest.atto'),obj=join(dir,'guest.o'),host=join(dir,'host.c'),exe=join(dir,'guest');
function run(cmd,args,encoding='utf8'){let r=spawnSync(cmd,args,{encoding,timeout:60000});assert.ifError(r.error);assert.equal(r.signal,null);return r;}
function ok(cmd,args,encoding='utf8'){let r=run(cmd,args,encoding);assert.equal(r.status,0,String(r.stderr));return r.stdout;}
const min=-(1n<<63n),max=(1n<<63n)-1n;
const c64=x=>x===min?'INT64_MIN':x===max?'INT64_MAX':x<0n?'(-INT64_C('+(-x)+'))':'INT64_C('+x+')';
const values=[...Array.from({length:62},(_,i)=>BigInt(i)),min,max];
const pred=values.map(v=>'x eq '+v).join(' || ');
const def='const Pattern p = match |x| -> '+pred+';';
let probes=0,negative=0,execs=0;
async function guest(source,cases){
 await writeFile(src,source);const bytes=ok(compiler,['emit-object',src],null);assert(bytes.length>0);
 assert.deepEqual(ok(compiler,['emit-object',src],null),bytes);await writeFile(obj,bytes);assert.equal(ok('nm',['-u',obj]).trim(),'');
 let checks=cases.map(([x,want])=>'{ int64_t out=999; assert(oreslang_scalar_entry('+c64(x)+',0,0,0,&out)==0 && out=='+c64(want)+'); }').join('\n');
 await writeFile(host,'#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){'+checks+'return 0;}');
 for(const opt of ['-O0','-O2']){ok('cc',['-std=c11','-Wall','-Wextra','-Werror',opt,host,obj,'-o',exe]);ok(exe,[]);execs++;}
 probes+=cases.length;
}
const root=(defs,arms,subject='v')=>defs+' pub fnc main(int v): int { return match<int> '+subject+' over '+arms+' end; }';
try{
 await guest(root(def,'p -> 42, _ -> 17'),[...values.map(v=>[v,42n]),[-1n,17n],[62n,17n],[4294967296n,17n]]);
 await guest(root('const Pattern[] ps = [on 1,match |x| -> x eq 7 || x eq 4294967303];','ps[0] -> 17, ps[1] -> 42, _ -> 0'),[[1n,17n],[7n,42n],[4294967303n,42n],[9n,0n]]);
 await guest(root('const Pattern p = match |x| -> x eq 7;','p -> 42, _ -> 17','v+1'),[[6n,42n],[7n,17n]]);
 for(const [source,diag] of [
 [root(def.replace(';',' || x eq 62;'),'p -> 42, _ -> 0'),/matcher alternatives exceed 64/],
 [root('const Pattern p = match |x| -> x eq 5 || x eq 5;','p -> 42, _ -> 0'),/duplicate matcher/],
 [root('const Pattern p = match |x| -> y eq 5;','p -> 42, _ -> 0'),/own subject/],
 [root('const Pattern p = match |x| -> x eq y;','p -> 42, _ -> 0'),/signed i64 literal/],
 [root('const Pattern p = match |x| -> x eq 5 | | x eq 7;','p -> 42, _ -> 0'),/contiguous/],
 [root(def,'p -> 42, on 5 -> 0, _ -> 0'),/overlapping/],
 [root('const Pattern[] ps = [on 1];','ps[1] -> 42, _ -> 0'),/index out of range/],
 [root(def,'p -> 42'),/unexpected token|expected/],
 [root(def,'p -> 42, _ -> 0','true'),/scalar|unsupported/]
 ]){await writeFile(src,source);const r=run(compiler,['emit-object',src],null);assert.equal(r.status,1,String(r.stderr));assert.equal(r.stdout.length,0);assert.match(String(r.stderr),diag);negative++;}
 assert.equal(probes,73);assert.equal(negative,9);assert.equal(execs,6);
 console.log('CRANELIFT_CLOSED_MATCHER_NATIVE_PASS probes='+probes+' executions='+execs+' negative='+negative);
}finally{await rm(dir,{recursive:true,force:true});}
