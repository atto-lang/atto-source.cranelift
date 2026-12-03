import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
const [compilerArg,fixtureArg,carrierArg,adapterArg,includeArg]=process.argv.slice(2);
assert.ok(compilerArg&&fixtureArg&&carrierArg&&adapterArg&&includeArg);
const compiler=resolve(compilerArg),root=resolve(fixtureArg),carrier=resolve(carrierArg),adapter=resolve(adapterArg),include=resolve(includeArg);
const manifest=JSON.parse(readFileSync(join(root,'manifest.json'),'utf8'));assert.equal(manifest.cases.length,12);
const dir=mkdtempSync(join(tmpdir(),'atto-clif-heap32-'));
const run=(cmd,args)=>{const r=spawnSync(cmd,args,{timeout:60000,maxBuffer:2*1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;};
const ok=(cmd,args)=>{const r=run(cmd,args);assert.equal(r.status,0,r.stderr.toString());return r.stdout;};
const sha=b=>createHash('sha256').update(b).digest('hex');
const inputs=[...Array.from({length:41},(_,i)=>BigInt(i-20)),-9223372036854775808n,-4294967296n,-2147483649n,-256n,255n,256n,2147483648n,4294967296n,9223372036854775807n];
function expected(id,i){
 if(id==='array-write-frame'&&i>=0n&&i<3n){const a=[11,22,33];a[Number(i)]=42;return {status:0,stdout:[a[0],42,a[2]].join('\n')+'\n'};}
 if(id==='tuple-dynamic-read'&&i>=0n&&i<2n)return {status:0,stdout:[11,42][Number(i)]+'\n'};
 return {status:10,stdout:''};
}
function result(exe,args,want){const r=run(exe,args);assert.equal(r.stderr.toString(),'');assert.deepEqual({status:r.status,stdout:r.stdout.toString()},want);}
let closed=0,external=0,exhaustion=0,admission=0;
try{
 for(const c of manifest.cases){
  assert.match(c.id,/^[a-z0-9-]+$/);assert.equal(c.path,c.id+'.atto');
  const file=join(root,c.path),bytes=readFileSync(file);
  assert.equal(createHash('sha1').update('blob '+bytes.length+'\0').update(bytes).digest('hex'),c.blob);
  for(const [mode,command] of [['stack','emit-sequence-object'],['heap32','emit-sequence-heap32-object-v1']]){
   const object=ok(compiler,[command,file]);assert.equal(object.subarray(0,4).toString('hex'),'7f454c46');
   const obj=join(dir,c.id+'-'+mode+'.o');writeFileSync(obj,object);
   const imports=ok('nm',['-u',obj]).toString().trim().split('\n').filter(Boolean).map(l=>l.trim().replace(/^U /,'')).sort();
   const allowed=mode==='heap32'?['atto_sequence_heap32_acquire','atto_sequence_heap32_release','atto_sequence_print_i64']:['atto_sequence_print_i64'];
   assert.ok(imports.every(x=>allowed.includes(x)));
   if(mode==='heap32')assert.ok(imports.includes('atto_sequence_heap32_acquire')&&imports.includes('atto_sequence_heap32_release'));
   for(const opt of ['-O0','-O2']){
    const exe=obj+opt+'.elf';ok('clang++',['-std=c++17',opt,'-I'+include,'-I'+adapter,carrier,obj,'-o',exe]);
    const want=c.expected.kind==='stdout'?{status:0,stdout:c.expected.value}:{status:10,stdout:c.expected.stdoutBeforeFailure};
    result(exe,[],want);closed++;
    if(c.expected.kind==='stdout')for(const i of inputs){result(exe,[String(i)],expected(c.id,i));external++;}
    if(mode==='heap32'){result(exe,['0','exhausted'],{status:12,stdout:''});exhaustion++;}
    console.log(JSON.stringify({id:c.id,mode,opt,object_sha256:sha(object),elf_sha256:sha(readFileSync(exe))}));
   }
  }
  if(c.id==='array-write-frame'){const r=run(compiler,['emit-sequence-heap32-object-v1',file,'1']);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);admission++;}
 }
 const ordinary=join(dir,'ordinary.atto');writeFileSync(ordinary,'pub fnc main(): int { return 0; }');
 const r=run(compiler,['emit-sequence-heap32-object-v1',ordinary]);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);admission++;
 assert.deepEqual([closed,external,exhaustion,admission],[48,400,24,2]);
 console.log('CRANELIFT_DIRECT_HEAP32_OBJECT_PASS closed=48 external=400 exhaustion=24 admission=2');
}finally{rmSync(dir,{recursive:true,force:true});}
